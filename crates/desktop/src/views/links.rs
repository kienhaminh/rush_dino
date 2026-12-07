//! Links clicked in chat and feed messages: a Space file link opens that file's window, a web
//! link opens in the system browser.

use gpui::{App, Global, WeakEntity};

use crate::models::spaces::{MessageLink, message_link};
use crate::state::AppState;

struct LinkTarget(WeakEntity<AppState>);
impl Global for LinkTarget {}

/// Lets message links reach the app state; called once at startup.
pub fn init(app_state: WeakEntity<AppState>, cx: &mut App) {
    cx.set_global(LinkTarget(app_state));
}

/// Opens a link clicked in a message.
pub fn open_message_link(href: &str, cx: &mut App) {
    match message_link(href) {
        MessageLink::SpaceFile { space_id, path } => {
            let Some(target) = cx.try_global::<LinkTarget>().map(|t| t.0.clone()) else {
                return;
            };
            let _ = target.update(cx, |state, cx| state.open_file_window(&space_id, &path, cx));
        }
        MessageLink::External => {
            let _ = open::that(href);
        }
        MessageLink::Ignored => {}
    }
}
