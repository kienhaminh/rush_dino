//! Opening a Space's desktop page from the rail, the Spaces catalog or a message link.

use gpui::Context;

use crate::models::space_pages::has_desktop_page;
use crate::state::{AppState, NavSection};

impl AppState {
    /// Shows the Office page `id` in the Office Space.
    pub fn open_office_page(&mut self, id: &str, cx: &mut Context<Self>) {
        self.open_space("office", cx);
        self.office_open(id, cx);
    }

    /// Shows `space_id`'s desktop page; a Space without one shows the Spaces catalog.
    pub fn open_space(&mut self, space_id: &str, cx: &mut Context<Self>) {
        self.navigate(NavSection::Spaces, cx);
        if has_desktop_page(space_id) {
            self.space_pages.active = Some(space_id.to_owned());
        }
        cx.notify();
    }

    /// Whether `space_id`'s page is the one on screen (its rail icon shows selected).
    pub fn space_page_open(&self, space_id: &str) -> bool {
        self.active_section == NavSection::Spaces
            && self.space_pages.active.as_deref() == Some(space_id)
    }
}
