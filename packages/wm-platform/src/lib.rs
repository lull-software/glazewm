#![warn(clippy::all, clippy::pedantic)]
#![allow(clippy::missing_errors_doc)]
#![feature(iterator_try_collect)]

mod dispatcher;
mod display;
mod display_listener;
mod error;
mod event_loop;
mod keybinding_listener;
mod menu_bar;
mod models;
mod mouse_listener;
mod native_window;
mod platform_event;
mod platform_impl;
mod single_instance;
mod thread_bound;
mod window_listener;

#[cfg(feature = "test_utils")]
pub mod test_utils;

pub use dispatcher::*;
pub use display::*;
pub use display_listener::*;
pub use error::*;
pub use event_loop::*;
pub use keybinding_listener::*;
pub use menu_bar::*;
pub use models::*;
pub use mouse_listener::*;
pub use native_window::*;
pub use platform_event::*;
pub use single_instance::*;
pub use thread_bound::*;
pub use window_listener::*;
// TODO: Avoid exposing `windows` crate types in the public API.
#[cfg(target_os = "windows")]
pub use windows::Win32::UI::WindowsAndMessaging::{
  SET_WINDOW_POS_FLAGS, SWP_ASYNCWINDOWPOS, SWP_FRAMECHANGED,
  SWP_NOACTIVATE, SWP_NOCOPYBITS, SWP_NOSENDCHANGING, WINDOW_EX_STYLE,
  WINDOW_STYLE, WS_CAPTION, WS_CHILD, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
  WS_MAXIMIZEBOX,
};

/// Updates the border overlay position for a managed window.
#[cfg(target_os = "macos")]
pub fn macos_update_border_position(window_id: WindowId, frame: &Rect) {
  if let Err(error) =
    platform_impl::update_border_position(window_id, frame)
  {
    tracing::warn!("Failed to update border overlay position: {error}");
  }
}

/// Makes a window's border follow mouse drag events while it is dragged.
///
/// Drag events arrive faster than queued accessibility events, so the
/// border keeps pace with the window.
///
/// Bounds are read from the current native tab's window ID, since a tab
/// switch can change it while the border stays keyed by `id()`.
#[cfg(target_os = "macos")]
pub fn macos_set_drag_border_window(
  window: &NativeWindow,
  is_dragging: bool,
) {
  let bounds_id = window.inner.current_window_id().unwrap_or(window.id());
  platform_impl::set_drag_border_window(
    window.id(),
    bounds_id,
    is_dragging,
  );
}

/// Orders every border overlay directly above its window.
///
/// Call after anything that can raise a window, such as a click or an
/// application activation, since that hides the border behind it.
#[cfg(target_os = "macos")]
pub fn macos_restack_borders() {
  if let Err(error) = platform_impl::restack_borders() {
    tracing::warn!("Failed to restack border overlays: {error}");
  }
}

/// Removes the border overlay for a managed window.
#[cfg(target_os = "macos")]
pub fn macos_remove_border(window_id: WindowId) {
  if let Err(error) = platform_impl::remove_border(window_id) {
    tracing::warn!("Failed to remove border overlay: {error}");
  }
}
