use std::{
  os::raw::c_void,
  ptr::NonNull,
  time::{Duration, Instant},
};

use objc2_core_foundation::{CFMachPort, CFRetained};
use objc2_core_graphics::{
  CGEvent, CGEventField, CGEventMask, CGEventTapLocation,
  CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy, CGEventType,
};
use tokio::sync::mpsc;

use super::event_tap::{EventTapHandle, TapThread};
use crate::{
  mouse_listener::MouseEventKind,
  platform_event::{MouseButton, MouseEvent, PressedButtons},
  Dispatcher, Error, Point, WindowId,
};

/// Data shared with the `CGEventTap` callback.
struct CallbackData {
  event_tx: mpsc::UnboundedSender<MouseEvent>,

  /// Handle used to re-enable the event tap from its callback.
  event_tap: EventTapHandle,

  /// Pressed button state tracked from events.
  pressed_buttons: PressedButtons,

  /// Timestamp of the last emitted `Move` event for throttling.
  last_move_emission: Option<Instant>,

  /// Whether `Move` events are forwarded. Drag events are always tapped
  /// to keep the dragged window's border in step.
  emit_moves: bool,

  /// PID of this process, used to ignore self-posted events.
  own_pid: i64,
}

impl CallbackData {
  /// Creates callback state for the given enabled event kinds.
  fn new(
    event_tx: mpsc::UnboundedSender<MouseEvent>,
    enabled_events: &[MouseEventKind],
  ) -> Self {
    Self {
      event_tx,
      event_tap: EventTapHandle::default(),
      pressed_buttons: PressedButtons::default(),
      last_move_emission: None,
      emit_moves: enabled_events.contains(&MouseEventKind::Move),
      own_pid: i64::from(std::process::id()),
    }
  }
}

/// Platform-specific implementation of [`MouseListener`].
#[derive(Debug)]
pub(crate) struct MouseListener {
  event_tx: mpsc::UnboundedSender<MouseEvent>,

  /// Thread servicing the `CGEventTap`.
  tap_thread: Option<TapThread>,

  /// Pointer to [`CallbackData`], used by the `CGEventTap` callback.
  callback_data_ptr: Option<usize>,
}

impl MouseListener {
  /// Implements [`MouseListener::new`].
  pub(crate) fn new(
    enabled_events: &[MouseEventKind],
    event_tx: mpsc::UnboundedSender<MouseEvent>,
    _dispatcher: &Dispatcher,
  ) -> crate::Result<Self> {
    let mut listener = Self {
      event_tx,
      tap_thread: None,
      callback_data_ptr: None,
    };
    listener.set_enabled_events(enabled_events)?;

    Ok(listener)
  }

  /// Implements [`MouseListener::enable`].
  #[allow(clippy::unnecessary_wraps)]
  pub(crate) fn enable(&mut self, enabled: bool) -> crate::Result<()> {
    if let Some(tap_thread) = &self.tap_thread {
      tap_thread.set_enabled(enabled);
    }

    Ok(())
  }

  /// Implements [`MouseListener::set_enabled_events`].
  pub(crate) fn set_enabled_events(
    &mut self,
    enabled_events: &[MouseEventKind],
  ) -> crate::Result<()> {
    let _ = self.terminate();

    let callback_data_ptr = {
      let data =
        Box::new(CallbackData::new(self.event_tx.clone(), enabled_events));
      Box::into_raw(data) as usize
    };

    let mask = Self::event_mask_from_enabled(enabled_events);
    let tap_thread = TapThread::spawn("glazewm-mouse-tap", move || {
      Self::create_event_tap(mask, callback_data_ptr)
    })
    .inspect_err(|_| {
      // Clean up the callback data if event tap creation fails.
      let _ =
        unsafe { Box::from_raw(callback_data_ptr as *mut CallbackData) };
    })?;

    self.callback_data_ptr = Some(callback_data_ptr);
    self.tap_thread = Some(tap_thread);

    Ok(())
  }

  /// Implements [`MouseListener::terminate`].
  #[allow(clippy::unnecessary_wraps)]
  pub(crate) fn terminate(&mut self) -> crate::Result<()> {
    // Stop the tap before freeing the callback data it uses.
    if let Some(mut tap_thread) = self.tap_thread.take() {
      tap_thread.stop();
    }

    // Clean up the callback data if it exists.
    if let Some(ptr) = self.callback_data_ptr.take() {
      let _ = unsafe { Box::from_raw(ptr as *mut CallbackData) };
    }

    Ok(())
  }

  /// Creates a `CGEventTap` for mouse events. Runs on the tap thread.
  fn create_event_tap(
    mask: CGEventMask,
    callback_data_ptr: usize,
  ) -> crate::Result<CFRetained<CFMachPort>> {
    let tap_port = unsafe {
      CGEvent::tap_create(
        CGEventTapLocation::AnnotatedSessionEventTap,
        CGEventTapPlacement::HeadInsertEventTap,
        // Mouse events are only observed. An active tap holds every drag
        // event until the callback returns, so a busy thread stalls and
        // cancels native window resizes.
        CGEventTapOptions::ListenOnly,
        mask,
        Some(Self::mouse_event_callback),
        callback_data_ptr as *mut c_void,
      )
      .ok_or_else(|| {
        Error::Platform(
          "Failed to create `CGEventTap`. Accessibility permissions may be required.".to_string(),
        )
      })
    }?;

    // Make the event tap available to its callback before it is added to
    // the run loop, which is when callbacks can start being delivered.
    let callback_data =
      unsafe { &mut *(callback_data_ptr as *mut CallbackData) };
    callback_data.event_tap.set(&tap_port);

    Ok(tap_port)
  }

  /// Gets the `CGEvent` mask for the enabled mouse events.
  fn event_mask_from_enabled(
    enabled_events: &[MouseEventKind],
  ) -> CGEventMask {
    let mut mask = 0u64;

    for event in enabled_events {
      match event {
        MouseEventKind::Move => {
          // NOTE: `MouseMoved` doesn't get triggered when clicking and
          // dragging. Therefore, we also listen for `LeftMouseDragged`
          // and `RightMouseDragged` events.
          mask |= 1u64 << u64::from(CGEventType::MouseMoved.0);
          mask |= 1u64 << u64::from(CGEventType::LeftMouseDragged.0);
          mask |= 1u64 << u64::from(CGEventType::RightMouseDragged.0);
        }
        MouseEventKind::LeftButtonDown => {
          mask |= 1u64 << u64::from(CGEventType::LeftMouseDown.0);
        }
        MouseEventKind::RightButtonDown => {
          mask |= 1u64 << u64::from(CGEventType::RightMouseDown.0);
        }
        MouseEventKind::LeftButtonUp => {
          mask |= 1u64 << u64::from(CGEventType::LeftMouseUp.0);
          // Drag events let the dragged window's border follow the cursor
          // without waiting for queued accessibility events.
          mask |= 1u64 << u64::from(CGEventType::LeftMouseDragged.0);
        }
        MouseEventKind::RightButtonUp => {
          mask |= 1u64 << u64::from(CGEventType::RightMouseUp.0);
        }
      }
    }

    mask
  }

  /// Callback for the `CGEventTap`.
  extern "C-unwind" fn mouse_event_callback(
    _: CGEventTapProxy,
    cg_event_type: CGEventType,
    mut cg_event: NonNull<CGEvent>,
    user_info: *mut c_void,
  ) -> *mut CGEvent {
    if user_info.is_null() {
      tracing::error!("Null pointer passed to mouse event callback.");
      return unsafe { cg_event.as_mut() };
    }

    let data = unsafe { &mut *user_info.cast::<CallbackData>() };

    if data.event_tap.reenable_if_disabled(cg_event_type) {
      return unsafe { cg_event.as_mut() };
    }

    // Ignore events posted by this process. Focusing a window posts a
    // synthetic mouse down/up pair to make it the key window, and the
    // tap sees the up event. Treating it as a real click would, for
    // example, end an in-progress window drag.
    let source_pid = CGEvent::integer_value_field(
      Some(unsafe { cg_event.as_ref() }),
      CGEventField::EventSourceUnixProcessID,
    );

    if source_pid == data.own_pid {
      return unsafe { cg_event.as_mut() };
    }

    if cg_event_type == CGEventType::LeftMouseDragged {
      super::follow_drag_border();
    }

    // Map a `CGEventType` to a `MouseEventKind`.
    let event_kind = match cg_event_type {
      CGEventType::LeftMouseDown => MouseEventKind::LeftButtonDown,
      CGEventType::LeftMouseUp => MouseEventKind::LeftButtonUp,
      CGEventType::RightMouseDown => MouseEventKind::RightButtonDown,
      CGEventType::RightMouseUp => MouseEventKind::RightButtonUp,
      _ => MouseEventKind::Move,
    };

    // Extract the cursor position from the `CGEvent`.
    let cg_event_ref = unsafe { cg_event.as_ref() };
    let position = {
      let cg_point = CGEvent::location(Some(cg_event_ref));

      #[allow(clippy::cast_possible_truncation)]
      Point {
        x: cg_point.x as i32,
        y: cg_point.y as i32,
      }
    };

    // NOTE: Unfortunately quite unreliable. Returns 0 in most cases with
    // the real window ID interspersed every so often. Often a 100–200ms
    // delay before the real window ID is returned.
    let window_below_cursor = {
      let window_id = CGEvent::integer_value_field(
        Some(cg_event_ref),
        CGEventField::MouseEventWindowUnderMousePointer,
      );

      if window_id == 0 {
        None
      } else {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        Some(WindowId(window_id as u32))
      }
    };

    data.pressed_buttons.update(event_kind);

    // Throttle mouse move events so that there's a minimum of 50ms between
    // each emission. State change events (button down/up) always get
    // emitted.
    let should_emit = match event_kind {
      MouseEventKind::Move if !data.emit_moves => false,
      MouseEventKind::Move => {
        let has_elapsed_throttle =
          data.last_move_emission.is_none_or(|timestamp| {
            timestamp.elapsed() >= Duration::from_millis(50)
          });

        // TODO: This is a hack to let through mouse move events when
        // they contain a window ID. macOS sporadically includes the
        // window ID on mouse events.
        has_elapsed_throttle || window_below_cursor.is_some()
      }
      _ => true,
    };

    let mouse_event = match event_kind {
      MouseEventKind::LeftButtonDown => MouseEvent::ButtonDown {
        position,
        button: MouseButton::Left,
        pressed_buttons: data.pressed_buttons,
      },
      MouseEventKind::LeftButtonUp => MouseEvent::ButtonUp {
        position,
        button: MouseButton::Left,
        pressed_buttons: data.pressed_buttons,
      },
      MouseEventKind::RightButtonDown => MouseEvent::ButtonDown {
        position,
        button: MouseButton::Right,
        pressed_buttons: data.pressed_buttons,
      },
      MouseEventKind::RightButtonUp => MouseEvent::ButtonUp {
        position,
        button: MouseButton::Right,
        pressed_buttons: data.pressed_buttons,
      },
      MouseEventKind::Move => MouseEvent::Move {
        position,
        pressed_buttons: data.pressed_buttons,
        window_below_cursor,
      },
    };

    if should_emit {
      let _ = data.event_tx.send(mouse_event);

      if event_kind == MouseEventKind::Move {
        data.last_move_emission = Some(Instant::now());
      }
    }

    unsafe { cg_event.as_mut() }
  }
}

impl Drop for MouseListener {
  fn drop(&mut self) {
    if let Err(err) = self.terminate() {
      tracing::warn!("Failed to terminate mouse listener: {}", err);
    }
  }
}
