//! Opening a file: every "open this file" in the app (the file list, chat links, Working now,
//! a new file) asks [`AppState::open_file`], and My Space shows it as a page in the main window.

use gpui::Context;

use super::FileKind;
use crate::models::spaces::{canonical_space_id, space_relative_path};
use crate::state::{AppState, NavSection};

/// A file shown as a page, and the page Back returns to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilePlace {
    pub space_id: String,
    pub path: String,
    pub from: NavSection,
}

/// What the app asked of My Space's page since its last frame. The page answers it, because
/// only it can ask about unsaved edits first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileRequest {
    Open(FilePlace),
    /// The sidebar's My Space while a file is open: back to the folder.
    ShowFolder,
}

impl AppState {
    /// Shows a file as a page of My Space. The file that is open already stays as it is; a
    /// kind no page shows is only revealed in Finder.
    pub fn open_file(&mut self, space_id: &str, path: &str, cx: &mut Context<Self>) {
        // Links come from bots: only a path inside the Space opens.
        if !space_relative_path(path) {
            return;
        }
        let space_id = canonical_space_id(space_id);
        let kind = self.file_kind(space_id, path);
        if !self.plugins.file_enabled(kind) || !kind.opens_as_page() {
            if self.plugins.view_enabled("space") {
                self.reveal_file(space_id, path, cx);
            } else {
                self.last_error = Some(
                    "This file has no active viewer. Enable its editor or My Space in Plugins."
                        .into(),
                );
                cx.notify();
            }
            return;
        }
        let open = self.file_page.as_ref();
        if open.is_none_or(|file| file.space_id != space_id || file.path != path) {
            // From one file to the next, Back still leaves to where the first was opened.
            let from = match open {
                Some(file) if self.active_section == NavSection::Spaces => file.from,
                _ => self.active_section,
            };
            self.file_request = Some(FileRequest::Open(FilePlace {
                space_id: space_id.to_owned(),
                path: path.to_owned(),
                from,
            }));
        }
        self.show_section(NavSection::Spaces, cx);
        cx.notify();
    }

    /// Shows a file in Finder, never runs it (an app or a script opens nothing here).
    pub fn reveal_file(&mut self, space_id: &str, path: &str, cx: &mut Context<Self>) {
        let Some(api) = self.api.as_ref() else { return };
        self.spaces.action_error = api
            .local_space_path(space_id, path)
            .map_err(|err| err.message)
            .and_then(|full| match full.parent() {
                Some(folder) if full.exists() => open::that(folder)
                    .map_err(|err| format!("Could not show the file in Finder: {err}")),
                _ => Err("Local file is unavailable.".into()),
            })
            .err();
        cx.notify();
    }

    /// A path's kind as its Space's tree lists it, else by its extension.
    pub(crate) fn file_kind(&self, space_id: &str, path: &str) -> FileKind {
        let kind = self
            .spaces
            .trees
            .get(space_id)
            .and_then(|tree| tree.ready())
            .and_then(|tree| tree.entries.iter().find(|e| e.path == path))
            .map_or_else(|| FileKind::from_name(path), |e| e.kind);
        self.plugins.editor_kind(kind)
    }
}
