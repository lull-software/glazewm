use objc2::{
  define_class, msg_send, rc::Retained, runtime::AnyObject, sel,
  AnyThread, DefinedClass, MainThreadMarker,
};
use objc2_app_kit::{
  NSColor, NSFont, NSFontAttributeName, NSFontWeightBold,
  NSFontWeightRegular, NSForegroundColorAttributeName, NSStatusBar,
  NSStatusBarButton, NSStatusItem, NSVariableStatusItemLength,
};
use objc2_foundation::{
  NSAttributedString, NSDictionary, NSObject, NSString,
};
use tokio::sync::mpsc;

use crate::{Dispatcher, MenuBarItem, MenuBarItemStyle, ThreadBound};

/// Platform-specific implementation of [`MenuBar`].
pub(crate) struct MenuBar {
  /// Status items in left-to-right order, bound to the main thread.
  status_items: ThreadBound<Vec<StatusItem>>,

  click_tx: mpsc::UnboundedSender<String>,
}

impl MenuBar {
  /// Creates an instance of `MenuBar` without any status items.
  pub(crate) fn new(
    click_tx: mpsc::UnboundedSender<String>,
    dispatcher: &Dispatcher,
  ) -> crate::Result<Self> {
    let status_items = dispatcher.dispatch_sync(|| {
      ThreadBound::new(Vec::new(), dispatcher.clone())
    })?;

    Ok(Self {
      status_items,
      click_tx,
    })
  }

  /// Removes all status items and adds one for each item.
  pub(crate) fn rebuild(
    &mut self,
    items: &[MenuBarItem],
  ) -> crate::Result<()> {
    let click_tx = &self.click_tx;

    self.status_items.with_mut(|status_items| {
      let mtm =
        MainThreadMarker::new().ok_or(crate::Error::NotMainThread)?;

      status_items.clear();

      // macOS adds each status item to the left of the existing ones, so
      // they are added from right to left.
      let mut new_status_items = items
        .iter()
        .rev()
        .map(|item| StatusItem::new(item, click_tx, mtm))
        .collect::<crate::Result<Vec<_>>>()?;

      new_status_items.reverse();
      *status_items = new_status_items;
      Ok(())
    })?
  }

  /// Restyles the status items in place.
  ///
  /// `items` must have the same IDs, in the same order, as the items of
  /// the last `rebuild`.
  pub(crate) fn update(
    &mut self,
    items: &[MenuBarItem],
  ) -> crate::Result<()> {
    self.status_items.with_mut(|status_items| {
      for (status_item, item) in status_items.iter().zip(items) {
        status_item
          .button
          .setAttributedTitle(&attributed_title(item));
      }
    })
  }
}

/// A status item in the system menu bar.
///
/// The status item is removed from the menu bar on drop.
struct StatusItem {
  ns_item: Retained<NSStatusItem>,

  button: Retained<NSStatusBarButton>,

  /// Receiver of the button's clicks. Kept alive here, since the button
  /// only holds a weak reference to it.
  _click_target: Retained<ClickTarget>,
}

impl StatusItem {
  /// Adds a status item for `item` to the left of all existing ones.
  fn new(
    item: &MenuBarItem,
    click_tx: &mpsc::UnboundedSender<String>,
    mtm: MainThreadMarker,
  ) -> crate::Result<Self> {
    let ns_item = NSStatusBar::systemStatusBar()
      .statusItemWithLength(NSVariableStatusItemLength);

    let button = ns_item.button(mtm).ok_or_else(|| {
      crate::Error::Platform("Status item has no button.".to_string())
    })?;

    let click_target = ClickTarget::new(item.id.clone(), click_tx.clone());

    // SAFETY: `ClickTarget` implements the `onClick:` action, and is
    // retained for as long as the button exists.
    unsafe {
      button.setTarget(Some(&click_target));
      button.setAction(Some(sel!(onClick:)));
    }

    button.setAttributedTitle(&attributed_title(item));

    Ok(Self {
      ns_item,
      button,
      _click_target: click_target,
    })
  }
}

impl Drop for StatusItem {
  fn drop(&mut self) {
    NSStatusBar::systemStatusBar().removeStatusItem(&self.ns_item);
  }
}

/// Instance variables for `ClickTarget`.
struct ClickTargetIvars {
  /// ID of the item that the clicked button shows.
  item_id: String,

  click_tx: mpsc::UnboundedSender<String>,
}

define_class! {
  // SAFETY:
  // - The superclass `NSObject` does not have any subclassing requirements.
  // - `ClickTarget` does not implement `Drop`.
  /// Receiver of a status item button's click action.
  #[unsafe(super(NSObject))]
  #[name = "GlazeWMMenuBarClickTarget"]
  #[ivars = ClickTargetIvars]
  struct ClickTarget;

  // SAFETY: The method signature matches the action message that
  // `NSControl` sends to its target.
  impl ClickTarget {
    /// Sends the item ID through the click channel.
    #[unsafe(method(onClick:))]
    fn on_click(&self, _sender: &AnyObject) {
      let ivars = self.ivars();

      if let Err(err) = ivars.click_tx.send(ivars.item_id.clone()) {
        tracing::warn!("Failed to send menu bar click: {err}");
      }
    }
  }
}

impl ClickTarget {
  /// Creates a target that sends `item_id` through `click_tx` on each
  /// click.
  fn new(
    item_id: String,
    click_tx: mpsc::UnboundedSender<String>,
  ) -> Retained<Self> {
    let instance =
      Self::alloc().set_ivars(ClickTargetIvars { item_id, click_tx });

    // SAFETY: The signature of `NSObject`'s `init` method is correct.
    unsafe { msg_send![super(instance), init] }
  }
}

/// Creates the button title for `item`, styled in the menu bar's font.
///
/// Uses dynamic system colors, which adapt to the menu bar's light or
/// dark appearance.
fn attributed_title(item: &MenuBarItem) -> Retained<NSAttributedString> {
  let font_size = NSFont::menuBarFontOfSize(0.0).pointSize();

  // SAFETY: The font weight constants are immutable AppKit statics.
  let (weight, color) = unsafe {
    match item.style {
      MenuBarItemStyle::Emphasized => {
        (NSFontWeightBold, NSColor::labelColor())
      }
      MenuBarItemStyle::Normal => {
        (NSFontWeightRegular, NSColor::labelColor())
      }
      MenuBarItemStyle::Dimmed => {
        (NSFontWeightRegular, NSColor::secondaryLabelColor())
      }
    }
  };

  let font = NSFont::systemFontOfSize_weight(font_size, weight);
  let font: &AnyObject = &font;
  let color: &AnyObject = &color;

  // SAFETY: The attribute name constants are immutable AppKit statics.
  let attributes = NSDictionary::from_slices(
    unsafe { &[NSFontAttributeName, NSForegroundColorAttributeName] },
    &[font, color],
  );

  // SAFETY: Each attribute value has the type that its name requires.
  unsafe {
    NSAttributedString::new_with_attributes(
      &NSString::from_str(&item.title),
      &attributes,
    )
  }
}
