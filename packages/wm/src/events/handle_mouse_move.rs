use anyhow::Context;
#[cfg(target_os = "macos")]
use wm_common::try_warn;
#[cfg(target_os = "macos")]
use wm_platform::{macos_update_border_position, NativeWindowExtMacOs};
use wm_platform::{MouseButton, MouseEvent};

use crate::{
  commands::container::set_focused_descendant, traits::CommonGetters,
  user_config::UserConfig, wm_state::WmState,
};
#[cfg(target_os = "macos")]
use crate::{
  events::handle_window_moved_or_resized_end, traits::WindowGetters,
};

pub fn handle_mouse_move(
  event: &MouseEvent,
  state: &mut WmState,
  config: &UserConfig,
) -> anyhow::Result<()> {
  // Ignore mouse move events if the WM is paused. The mouse listener
  // should anyways be disabled when the WM is paused, but this is just in
  // case any events slipped through while disabling.
  if state.is_paused {
    return Ok(());
  }

  // On macOS, detect when a window drag operation has ended by listening
  // to the release of left click.
  //
  // This cannot be used for Windows, since it leads to race conditions
  // where the mouse event comes in before the `MovedOrResized` event with
  // `is_interactive_end`. For example, if the user drags to maximize a
  // window, the WS_MAXIMIZED state is sometimes set after the mouse event.
  #[cfg(target_os = "macos")]
  if let MouseEvent::ButtonUp { button, .. } = event {
    if *button == MouseButton::Left {
      let active_drag_windows = state
        .windows()
        .into_iter()
        .filter(|window| window.active_drag().is_some());

      // Only one window should ever be actively dragged at a time, but
      // just in case, iterate over all active drag windows.
      for window in active_drag_windows {
        window.native().cancel_pending_frame_retry();
        let new_rect = try_warn!(window.native().committed_frame());

        // A same-monitor floating drop queues no redraw. Always finish
        // the overlay movement before handling the drop.
        macos_update_border_position(window.native().id(), &new_rect);

        window.update_native_properties(|properties| {
          properties.frame = new_rect;
        });

        handle_window_moved_or_resized_end(&window, state, config)?;
      }
    }

    return Ok(());
  }

  if let MouseEvent::Move {
    pressed_buttons,
    // LINT: `window_below_cursor` is only used on macOS.
    #[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
    window_below_cursor,
    position,
    ..
  } = event
  {
    #[cfg(target_os = "macos")]
    if !state.is_focus_synced
      && config.value.general.focus_follows_cursor
      && !pressed_buttons.contains(&MouseButton::Left)
      && !pressed_buttons.contains(&MouseButton::Right)
    {
      recheck_focus_sync(state);
    }

    // Ignore event if left/right-click is down. Otherwise, this causes
    // focus to jitter when a window is being resized by its drag
    // handles. Also ignore if the OS focused window isn't the same as
    // the WM's focused window.
    if pressed_buttons.contains(&MouseButton::Left)
      || pressed_buttons.contains(&MouseButton::Right)
      || !state.is_focus_synced
      || !config.value.general.focus_follows_cursor
    {
      return Ok(());
    }

    let window_under_cursor = {
      #[cfg(target_os = "macos")]
      {
        window_below_cursor.and_then(|window_id| {
          use crate::traits::WindowGetters;

          state
            .windows()
            .into_iter()
            .find(|w| w.native().id() == window_id)
        })
      }
      #[cfg(target_os = "windows")]
      {
        state
          .dispatcher
          .window_from_point(position)?
          .and_then(|native| state.window_from_native(&native))
      }
    };

    // Set focus to whichever window is currently under the cursor.
    if let Some(window) = window_under_cursor {
      let focused_container =
        state.focused_container().context("No focused container.")?;

      if focused_container.id() != window.id() {
        set_focused_descendant(&window.as_container(), None);
        state.pending_sync.queue_focus_change();
      }
    } else {
      // Focus the monitor if no window is under the cursor.
      let cursor_monitor = state
        .monitor_at_point(position)
        .context("No monitor under cursor.")?;

      let focused_monitor = state
        .focused_container()
        .context("No focused container.")?
        .monitor()
        .context("Focused container has no monitor.")?;

      // Avoid setting focus to the same monitor.
      if cursor_monitor.id() != focused_monitor.id() {
        set_focused_descendant(&cursor_monitor.as_container(), None);
        state.pending_sync.queue_focus_change();
      }
    }
  }

  Ok(())
}

/// Minimum time between OS focus queries while focus is not synced.
#[cfg(target_os = "macos")]
const FOCUS_SYNC_RECHECK_INTERVAL: std::time::Duration =
  std::time::Duration::from_millis(300);

/// Re-reads the OS focused window to recover a lost focus sync.
///
/// Focusing a window the WM doesn't manage (e.g. a Raycast or Spotlight
/// panel) clears the sync. Closing such a panel often hands focus back
/// without a focus event, because the previously active application never
/// stopped being active. Without this check, focus follows cursor stays
/// off until the next focus event.
#[cfg(target_os = "macos")]
fn recheck_focus_sync(state: &mut WmState) {
  if state
    .focus_sync_checked_at
    .is_some_and(|time| time.elapsed() < FOCUS_SYNC_RECHECK_INTERVAL)
  {
    return;
  }

  state.focus_sync_checked_at = Some(std::time::Instant::now());

  let (Ok(os_focused), Some(focused_container)) =
    (state.dispatcher.focused_window(), state.focused_container())
  else {
    return;
  };

  state.is_focus_synced = match focused_container.as_window_container() {
    Ok(window) => *window.native() == os_focused,
    _ => os_focused.is_desktop_window().unwrap_or(false),
  };

  if state.is_focus_synced {
    tracing::debug!("Recovered focus sync from the OS focused window.");
  }
}
