use std::{os::raw::c_void, ptr::NonNull};

use objc2_core_foundation::{CFMachPort, CFRetained};
use objc2_core_graphics::{
  CGEvent, CGEventField, CGEventFlags, CGEventMask, CGEventTapLocation,
  CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy, CGEventType,
};
use tokio::sync::mpsc;

use super::event_tap::{EventTapHandle, TapThread};
use crate::{Dispatcher, Error, Key, KeyCode};

/// A key event received from the keyboard hook.
#[derive(Clone, Debug)]
pub struct KeyEvent {
  /// The key that was pressed or released.
  pub key: Key,

  /// Key code that generated this event.
  #[allow(dead_code)]
  pub key_code: KeyCode,

  /// Whether the event is for a key press or release.
  pub is_keypress: bool,

  /// Modifier key flags at the time of the event.
  event_flags: CGEventFlags,
}

impl KeyEvent {
  /// Gets whether the specified key is currently pressed.
  pub fn is_key_down(&self, key: Key) -> bool {
    match key {
      Key::Cmd
      | Key::LCmd
      | Key::RCmd
      | Key::Win
      | Key::LWin
      | Key::RWin => {
        self.event_flags & CGEventFlags::MaskCommand
          != CGEventFlags::empty()
      }
      Key::Alt | Key::LAlt | Key::RAlt => {
        self.event_flags & CGEventFlags::MaskAlternate
          != CGEventFlags::empty()
      }
      Key::Ctrl | Key::LCtrl | Key::RCtrl => {
        self.event_flags & CGEventFlags::MaskControl
          != CGEventFlags::empty()
      }
      Key::Shift | Key::LShift | Key::RShift => {
        self.event_flags & CGEventFlags::MaskShift != CGEventFlags::empty()
      }
      _ => {
        // TODO: For non-modifier keys, check using CGEventSourceStateID.
        false
      }
    }
  }
}

/// Data shared with the `CGEventTap` callback.
struct CallbackData {
  callback: Box<dyn Fn(KeyEvent) -> bool + Send + Sync + 'static>,

  /// Channel signalled when macOS disables the event tap. Bounded to
  /// 1 so duplicate notifications are dropped via `try_send`.
  tap_disabled_tx: mpsc::Sender<()>,
  event_tap: EventTapHandle,
}

/// A system-wide low-level keyboard hook.
#[derive(Debug)]
pub struct KeyboardHook {
  /// Thread servicing the `CGEventTap`.
  tap_thread: Option<TapThread>,

  /// Pointer to [`CallbackData`], used by the `CGEventTap` callback.
  callback_ptr: Option<usize>,
}

impl KeyboardHook {
  /// Creates an instance of `KeyboardHook`.
  ///
  /// The callback is called for every keyboard event and returns `true` if
  /// the event should be intercepted.
  pub fn new<F>(
    callback: F,
    tap_disabled_tx: mpsc::Sender<()>,
    _dispatcher: &Dispatcher,
  ) -> crate::Result<Self>
  where
    F: Fn(KeyEvent) -> bool + Send + Sync + 'static,
  {
    let callback_ptr = {
      let data = Box::new(CallbackData {
        callback: Box::new(callback),
        tap_disabled_tx,
        event_tap: EventTapHandle::default(),
      });
      Box::into_raw(data) as usize
    };

    let tap_thread = TapThread::spawn("glazewm-keyboard-tap", move || {
      Self::create_event_tap(callback_ptr)
    })
    .inspect_err(|_| {
      // Clean up the callback data if event tap creation fails.
      let _ = unsafe { Box::from_raw(callback_ptr as *mut CallbackData) };
    })?;

    Ok(Self {
      tap_thread: Some(tap_thread),
      callback_ptr: Some(callback_ptr),
    })
  }

  /// Terminates the keyboard hook by invalidating the event tap.
  #[allow(clippy::unnecessary_wraps)]
  pub fn terminate(&mut self) -> crate::Result<()> {
    // Stop the tap before freeing the callback data it uses.
    if let Some(mut tap_thread) = self.tap_thread.take() {
      tap_thread.stop();
    }

    // Clean up the callback data if it exists.
    if let Some(ptr) = self.callback_ptr.take() {
      let _ = unsafe { Box::from_raw(ptr as *mut CallbackData) };
    }

    Ok(())
  }

  /// Creates a `CGEventTap` object. Runs on the tap thread.
  fn create_event_tap(
    callback_ptr: usize,
  ) -> crate::Result<CFRetained<CFMachPort>> {
    let mask: CGEventMask = (1u64 << u64::from(CGEventType::KeyDown.0))
      | (1u64 << u64::from(CGEventType::KeyUp.0));

    let tap_port = unsafe {
      CGEvent::tap_create(
        CGEventTapLocation::SessionEventTap,
        CGEventTapPlacement::HeadInsertEventTap,
        CGEventTapOptions::Default,
        mask,
        Some(Self::keyboard_event_callback),
        callback_ptr as *mut c_void,
      )
      .ok_or_else(|| {
        Error::Platform(
          "Failed to create `CGEventTap`. Accessibility permissions may be required."
            .to_string(),
        )
      })
    }?;

    // Make the event tap available to its callback before it is added to
    // the run loop, which is when callbacks can start being delivered.
    let callback_data =
      unsafe { &mut *(callback_ptr as *mut CallbackData) };
    callback_data.event_tap.set(&tap_port);

    Ok(tap_port)
  }

  /// Callback function for keyboard events.
  ///
  /// For use with `CGEventTap`.
  extern "C-unwind" fn keyboard_event_callback(
    _proxy: CGEventTapProxy,
    event_type: CGEventType,
    mut event: NonNull<CGEvent>,
    user_info: *mut c_void,
  ) -> *mut CGEvent {
    if user_info.is_null() {
      tracing::error!("Null pointer passed to keyboard event callback.");
      return unsafe { event.as_mut() };
    }

    // SAFETY: `user_info` is verified non-null above and points to a
    // valid `CallbackData` allocated in `KeyboardHook::new`.
    let data = unsafe { &*(user_info as *const CallbackData) };

    // Immediately re-enable a disabled event tap, then also request a
    // full listener restart to replace a potentially unhealthy tap.
    if data.event_tap.reenable_if_disabled(event_type) {
      let _ = data.tap_disabled_tx.try_send(());
      return unsafe { event.as_mut() };
    }

    // Extract the key code of the pressed/released key.
    let key_code = KeyCode(unsafe {
      CGEvent::integer_value_field(
        Some(event.as_ref()),
        CGEventField::KeyboardEventKeycode,
      )
    });

    // Try to convert the key code to a known key.
    let Ok(key) = Key::try_from(key_code) else {
      return unsafe { event.as_mut() };
    };

    let event_flags = unsafe { CGEvent::flags(Some(event.as_ref())) };
    let key_event = KeyEvent {
      key,
      key_code,
      is_keypress: event_type == CGEventType::KeyDown,
      event_flags,
    };

    let should_intercept = (data.callback)(key_event);

    if should_intercept {
      std::ptr::null_mut()
    } else {
      unsafe { event.as_mut() }
    }
  }
}

impl Drop for KeyboardHook {
  fn drop(&mut self) {
    let _ = self.terminate();
  }
}
