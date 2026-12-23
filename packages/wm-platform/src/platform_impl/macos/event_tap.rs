use std::{
  sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
  },
  thread::JoinHandle,
};

use objc2_core_foundation::{
  kCFRunLoopCommonModes, kCFRunLoopDefaultMode, CFMachPort, CFRetained,
  CFRunLoop,
};
use objc2_core_graphics::{CGEvent, CGEventType};

use crate::Error;

/// Event tap port that can be enabled or invalidated from any thread.
#[derive(Clone, Debug)]
struct TapPort(CFRetained<CFMachPort>);

// SAFETY: `CGEventTapEnable` and `CFMachPortInvalidate` are thread-safe.
unsafe impl Send for TapPort {}
unsafe impl Sync for TapPort {}

/// Run loop of an event tap thread.
#[derive(Debug)]
struct TapRunLoop(CFRetained<CFRunLoop>);

// SAFETY: `CFRunLoopStop` is thread-safe.
unsafe impl Send for TapRunLoop {}
unsafe impl Sync for TapRunLoop {}

/// A `CGEventTap` serviced by the run loop of its own thread.
///
/// Taps must not share the main thread. An active tap holds every event
/// until its callback returns, so a main thread blocked on an
/// accessibility call to a busy app stalled keyboard input system-wide.
#[derive(Debug)]
pub(super) struct TapThread {
  port: TapPort,
  run_loop: TapRunLoop,
  should_stop: Arc<AtomicBool>,
  thread: Option<JoinHandle<()>>,
}

impl TapThread {
  /// Spawns a thread that creates a tap with `create_tap` and services
  /// it until [`TapThread::stop`].
  pub(super) fn spawn<F>(name: &str, create_tap: F) -> crate::Result<Self>
  where
    F: FnOnce() -> crate::Result<CFRetained<CFMachPort>> + Send + 'static,
  {
    let (setup_tx, setup_rx) = std::sync::mpsc::channel();
    let should_stop = Arc::new(AtomicBool::new(false));
    let thread_should_stop = should_stop.clone();

    let thread = std::thread::Builder::new()
      .name(name.to_string())
      .spawn(move || {
        let setup = Self::register(create_tap);
        let is_registered = setup.is_ok();
        let _ = setup_tx.send(setup);

        if !is_registered {
          return;
        }

        // Run in slices so that a stop requested before the loop starts
        // running is still observed.
        while !thread_should_stop.load(Ordering::Acquire) {
          CFRunLoop::run_in_mode(
            unsafe { kCFRunLoopDefaultMode },
            0.5,
            false,
          );
        }
      })
      .map_err(|err| {
        Error::Platform(format!("Failed to spawn event tap thread: {err}"))
      })?;

    match setup_rx.recv() {
      Ok(Ok((port, run_loop))) => Ok(Self {
        port,
        run_loop,
        should_stop,
        thread: Some(thread),
      }),
      Ok(Err(err)) => {
        let _ = thread.join();
        Err(err)
      }
      Err(_) => {
        let _ = thread.join();
        Err(Error::Platform(
          "Event tap thread exited during setup.".to_string(),
        ))
      }
    }
  }

  /// Creates the tap and adds it to the current thread's run loop.
  fn register<F>(create_tap: F) -> crate::Result<(TapPort, TapRunLoop)>
  where
    F: FnOnce() -> crate::Result<CFRetained<CFMachPort>>,
  {
    let port = create_tap()?;

    let loop_source =
      CFMachPort::new_run_loop_source(None, Some(&port), 0).ok_or_else(
        || Error::Platform("Failed to create loop source".to_string()),
      )?;

    let run_loop = CFRunLoop::current().ok_or_else(|| {
      Error::Platform("Failed to get current run loop".to_string())
    })?;

    run_loop
      .add_source(Some(&loop_source), unsafe { kCFRunLoopCommonModes });

    CGEvent::tap_enable(&port, true);

    Ok((TapPort(port), TapRunLoop(run_loop)))
  }

  /// Enables or disables the tap.
  pub(super) fn set_enabled(&self, enabled: bool) {
    CGEvent::tap_enable(&self.port.0, enabled);
  }

  /// Invalidates the tap and waits for its thread to exit. The tap's
  /// callback no longer runs once this returns.
  pub(super) fn stop(&mut self) {
    let Some(thread) = self.thread.take() else {
      return;
    };

    self.should_stop.store(true, Ordering::Release);
    CFMachPort::invalidate(&self.port.0);
    self.run_loop.0.stop();

    // A callback stopping its own tap cannot wait for itself.
    if thread.thread().id() != std::thread::current().id() {
      let _ = thread.join();
    }
  }
}

impl Drop for TapThread {
  fn drop(&mut self) {
    self.stop();
  }
}

/// Handle to an event tap that can be accessed from its callback.
#[derive(Debug, Default)]
pub(super) struct EventTapHandle {
  tap_port: Option<TapPort>,
}

impl EventTapHandle {
  /// Stores a reference to the event tap for use by its callback.
  pub(super) fn set(&mut self, tap_port: &CFRetained<CFMachPort>) {
    self.tap_port = Some(TapPort(tap_port.clone()));
  }

  /// Re-enables the event tap when macOS reports that it was disabled.
  ///
  /// Returns whether the event is a tap-disabled notification and should
  /// therefore bypass normal event processing.
  pub(super) fn reenable_if_disabled(
    &self,
    event_type: CGEventType,
  ) -> bool {
    let reason = match event_type {
      CGEventType::TapDisabledByTimeout => "callback timeout",
      CGEventType::TapDisabledByUserInput => "user input",
      _ => return false,
    };

    if let Some(tap_port) = &self.tap_port {
      CGEvent::tap_enable(&tap_port.0, true);
      tracing::warn!(reason, "Re-enabled disabled macOS event tap.");
    } else {
      tracing::error!(
        reason,
        "Disabled macOS event tap is missing its callback handle."
      );
    }

    true
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn identifies_event_tap_disabled_notifications() {
    let handle = EventTapHandle::default();

    assert!(handle.reenable_if_disabled(CGEventType::TapDisabledByTimeout));
    assert!(
      handle.reenable_if_disabled(CGEventType::TapDisabledByUserInput)
    );
  }

  #[test]
  fn ignores_normal_input_events() {
    let handle = EventTapHandle::default();

    assert!(!handle.reenable_if_disabled(CGEventType::KeyDown));
    assert!(!handle.reenable_if_disabled(CGEventType::MouseMoved));
  }
}
