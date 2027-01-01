//! The open file, in place of the folder: opening one, and where each way out of it leads.

use super::*;

impl SpacesView {
    /// Answers what the app asked since the last change: a file to open, or the folder back.
    pub(super) fn take_file_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(request) = self
            .app_state
            .update(cx, |state, _| state.file_request.take())
        else {
            return;
        };
        match request {
            FileRequest::Open(place) => self.leave_file(Leave::Open(place), window, cx),
            FileRequest::ShowFolder => {
                let folder = self.target_folder.clone();
                self.leave_file(Leave::Folder(folder), window, cx);
            }
        }
    }

    /// Whether the open file has edits that closing the window would lose.
    pub(crate) fn unsaved_file(&self, cx: &gpui::App) -> bool {
        self.file
            .as_ref()
            .is_some_and(|(file, _)| file.read(cx).unsaved(cx))
    }

    /// Leaves the open file for `to`; its page asks about unsaved edits first.
    pub(crate) fn leave_file(&mut self, to: Leave, window: &mut Window, cx: &mut Context<Self>) {
        match &self.file {
            Some((file, _)) => file
                .clone()
                .update(cx, |file, cx| file.leave(to, window, cx)),
            None => self.go(to, window, cx),
        }
    }

    /// The open file is let go: shows what comes next.
    fn go(&mut self, to: Leave, window: &mut Window, cx: &mut Context<Self>) {
        self.file = None;
        let left = self
            .app_state
            .update(cx, |state, _| state.file_page.take())
            .map(|file| file.from);
        match to {
            Leave::Open(place) => self.show_file(place, window, cx),
            Leave::Back => {
                if let Some(from) = left.filter(|from| *from != NavSection::Spaces) {
                    self.app_state
                        .update(cx, |state, cx| state.show_section(from, cx));
                } else {
                    window.focus(&self.focus_handle, cx);
                }
            }
            Leave::Folder(path) => {
                self.library_search
                    .update(cx, |input, cx| input.set_value("", window, cx));
                self.browse(&path, cx);
                window.focus(&self.focus_handle, cx);
            }
            Leave::Window => crate::shell::tray::close_window(window, cx),
            Leave::Quit => cx.quit(),
            Leave::Gone => {}
        }
        self.app_state.update(cx, |state, cx| {
            state.cover_sidebar(cx);
            // The folder may have changed while the file covered it.
            if state.active_section == NavSection::Spaces && state.file_page.is_none() {
                if state.plugins.view_enabled("space") {
                    state.refresh_spaces(cx);
                } else {
                    state.show_section(NavSection::Chat, cx);
                }
            }
            cx.notify();
        });
        cx.notify();
    }

    fn show_file(&mut self, place: FilePlace, window: &mut Window, cx: &mut Context<Self>) {
        let kind = self
            .app_state
            .read(cx)
            .file_kind(&place.space_id, &place.path);
        if !self.app_state.read(cx).plugins.file_enabled(kind) {
            return;
        }
        let (app_state, space_id, path) = (
            self.app_state.clone(),
            place.space_id.clone(),
            place.path.clone(),
        );
        let file = cx.new(|cx| FilePage::new(app_state, space_id, path, kind, window, cx));
        window.focus(&gpui::Focusable::focus_handle(file.read(cx), cx), cx);
        let left = cx.subscribe_in(&file, window, |this, _, event: &LeaveNow, window, cx| {
            this.go(event.0.clone(), window, cx);
        });
        self.file = Some((file, left));
        self.app_state
            .update(cx, |state, _| state.file_page = Some(place));
    }

    /// The open file's page, for a capture to fill with a fixture.
    #[cfg(feature = "visual-snapshot")]
    pub fn file(&self) -> Option<Entity<FilePage>> {
        self.file.as_ref().map(|(file, _)| file.clone())
    }
}
