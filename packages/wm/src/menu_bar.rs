use wm_platform::{MenuBarItem, MenuBarItemStyle};

use crate::{traits::CommonGetters, wm_state::WmState};

/// Gets a menu bar item for each active workspace.
///
/// Returns items sorted by monitor from left-to-right, then by workspace
/// order within each monitor. Each item's ID is the workspace name, and
/// its title is the display name, falling back to the name. The focused
/// workspace is emphasized, and workspaces that are not displayed on
/// their monitor are dimmed.
pub fn menu_bar_workspaces(state: &WmState) -> Vec<MenuBarItem> {
  state
    .workspaces()
    .into_iter()
    .map(|workspace| {
      let config = workspace.config();

      let style = if workspace.has_focus(None) {
        MenuBarItemStyle::Emphasized
      } else if workspace.is_displayed() {
        MenuBarItemStyle::Normal
      } else {
        MenuBarItemStyle::Dimmed
      };

      MenuBarItem {
        title: config.display_name.unwrap_or_else(|| config.name.clone()),
        id: config.name,
        style,
      }
    })
    .collect()
}

#[cfg(test)]
mod tests {
  use tokio::sync::mpsc;
  use wm_platform::{Dispatcher, MenuBarItem, MenuBarItemStyle};

  use super::menu_bar_workspaces;
  use crate::{
    commands::container::{attach_container, set_focused_descendant},
    models::{Monitor, Workspace},
    wm_state::WmState,
  };

  /// Creates a `MenuBarItem` from string slices.
  fn item(id: &str, title: &str, style: MenuBarItemStyle) -> MenuBarItem {
    MenuBarItem {
      id: id.to_string(),
      title: title.to_string(),
      style,
    }
  }

  #[test]
  fn lists_workspaces_by_monitor_with_focus_and_visibility_styles() {
    let state = WmState::new(
      Dispatcher::mock(),
      mpsc::unbounded_channel().0,
      mpsc::unbounded_channel().0,
      mpsc::unbounded_channel().0,
    );

    // Names are out of order, so that sorting by name fails the test.
    // The first workspace attached to a monitor is its displayed one.
    let left_monitor = Monitor::mock()
      .workspaces(vec![
        Workspace::mock()
          .name("2".into())
          .display_name("web".into())
          .call(),
        Workspace::mock().name("5".into()).call(),
      ])
      .call();

    let focused_workspace = Workspace::mock().name("4".into()).call();
    let right_monitor = Monitor::mock()
      .workspaces(vec![
        Workspace::mock().name("1".into()).call(),
        focused_workspace.clone(),
      ])
      .call();

    for monitor in [left_monitor, right_monitor] {
      attach_container(
        &monitor.into(),
        &state.root_container.clone().into(),
        None,
      )
      .unwrap();
    }

    set_focused_descendant(&focused_workspace.into(), None);

    assert_eq!(
      menu_bar_workspaces(&state),
      vec![
        item("2", "web", MenuBarItemStyle::Normal),
        item("5", "5", MenuBarItemStyle::Dimmed),
        item("1", "1", MenuBarItemStyle::Dimmed),
        item("4", "4", MenuBarItemStyle::Emphasized),
      ]
    );
  }
}
