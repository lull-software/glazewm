use tokio::sync::mpsc;

use crate::{platform_impl, Dispatcher};

/// Text style of a [`MenuBarItem`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuBarItemStyle {
  /// Bold text.
  Emphasized,
  /// Regular text.
  Normal,
  /// Regular text in a secondary color.
  Dimmed,
}

/// A clickable text item in the menu bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuBarItem {
  /// Identifier reported by [`MenuBar::next_click`].
  pub id: String,
  pub title: String,
  pub style: MenuBarItemStyle,
}

/// A row of clickable text items in the menu bar.
///
/// # Platform-specific
///
/// - **Windows**: No-op. Items are never shown and clicks are never
///   reported.
pub struct MenuBar {
  /// Items as last passed to [`MenuBar::set_items`].
  items: Vec<MenuBarItem>,

  click_rx: mpsc::UnboundedReceiver<String>,

  /// Inner platform-specific menu bar.
  inner: platform_impl::MenuBar,
}

impl MenuBar {
  /// Creates a new [`MenuBar`] without any items.
  pub fn new(dispatcher: &Dispatcher) -> crate::Result<Self> {
    let (click_tx, click_rx) = mpsc::unbounded_channel();
    let inner = platform_impl::MenuBar::new(click_tx, dispatcher)?;

    Ok(Self {
      items: Vec::new(),
      click_rx,
      inner,
    })
  }

  /// Replaces the shown items, in left-to-right order.
  ///
  /// Does nothing if `items` equals the current items. Native items are
  /// recreated only when the IDs or their order change. Otherwise, they
  /// are updated in place.
  pub fn set_items(
    &mut self,
    items: Vec<MenuBarItem>,
  ) -> crate::Result<()> {
    if items == self.items {
      return Ok(());
    }

    let has_same_ids = items
      .iter()
      .map(|item| &item.id)
      .eq(self.items.iter().map(|item| &item.id));

    if has_same_ids {
      self.inner.update(&items)?;
    } else {
      self.inner.rebuild(&items)?;
    }

    self.items = items;
    Ok(())
  }

  /// Returns the ID of the next clicked item.
  ///
  /// Returns `None` if the channel has been closed.
  pub async fn next_click(&mut self) -> Option<String> {
    self.click_rx.recv().await
  }
}
