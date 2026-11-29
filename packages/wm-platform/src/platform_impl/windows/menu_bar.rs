use tokio::sync::mpsc;

use crate::{Dispatcher, MenuBarItem};

/// Platform-specific implementation of [`MenuBar`].
///
/// Windows has no menu bar, so all operations are no-ops.
pub(crate) struct MenuBar {
  /// Kept so that the click channel stays open, and `next_click` waits
  /// instead of returning `None`.
  _click_tx: mpsc::UnboundedSender<String>,
}

impl MenuBar {
  /// Creates an instance of `MenuBar`.
  #[allow(clippy::unnecessary_wraps)]
  pub(crate) fn new(
    click_tx: mpsc::UnboundedSender<String>,
    _dispatcher: &Dispatcher,
  ) -> crate::Result<Self> {
    Ok(Self {
      _click_tx: click_tx,
    })
  }

  /// Implements `MenuBar::set_items` when the item IDs change.
  #[allow(clippy::unnecessary_wraps, clippy::unused_self)]
  pub(crate) fn rebuild(
    &mut self,
    _items: &[MenuBarItem],
  ) -> crate::Result<()> {
    Ok(())
  }

  /// Implements `MenuBar::set_items` when the item IDs stay the same.
  #[allow(clippy::unnecessary_wraps, clippy::unused_self)]
  pub(crate) fn update(
    &mut self,
    _items: &[MenuBarItem],
  ) -> crate::Result<()> {
    Ok(())
  }
}
