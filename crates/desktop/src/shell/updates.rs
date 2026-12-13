//! The footer's update button: where "an update is ready", "installing" and "cannot talk to
//! the server" show up beside the Settings button. Nothing to show yet.

use gpui::{AnyElement, App, Entity};

use crate::state::AppState;

/// The update button for the sidebar footer (28px, between the spacer and the Settings
/// button), or `None` when there is nothing to do. The footer calls this on every render.
pub fn footer_button(_app_state: &Entity<AppState>, _cx: &App) -> Option<AnyElement> {
    None
}
