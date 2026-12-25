//! What the picked frame held after each save: looked at on the board, and put back.
use gpui::{AnyElement, Context, IntoElement as _};

use super::editor::Snapshot;
use super::{FilePage, spawn_api};
use crate::models::spaces::{PageVersion, file_stem, has_versions};
use crate::theme::{RushTheme, ghost_button};
use crate::views::file_page::document::{history_menu, version_label};
use crate::views::file_page::header::notice_line;

/// An earlier version of a frame, on the board in place of its file.
struct Earlier {
    path: String,
    version: PageVersion,
    text: String,
}

#[derive(Default)]
pub(super) struct FrameVersions {
    /// The frame they are of.
    path: Option<String>,
    /// What it held after each save, newest first.
    versions: Vec<PageVersion>,
    asked: u64,
    earlier: Option<Earlier>,
}

impl FrameVersions {
    pub(super) fn earlier_text(&self, path: &str) -> Option<&str> {
        let earlier = self.earlier.as_ref()?;
        (earlier.path == path).then_some(earlier.text.as_str())
    }

    #[cfg(all(test, feature = "visual-snapshot"))]
    pub(super) fn count(&self) -> usize {
        self.versions.len()
    }

    /// The board shows every frame as its file is.
    pub(super) fn close(&mut self) {
        self.earlier = None;
    }
}

impl FilePage {
    /// Reads what versions the picked frame has, after it was picked, read or saved.
    pub(super) fn load_frame_versions(&mut self, cx: &mut Context<Self>) {
        if !self.live.runs() {
            return;
        }
        let path = self
            .canvas
            .selected_frame
            .clone()
            .filter(|path| self.canvas.more_frames.is_empty() && has_versions(path));
        let state = &mut self.canvas_editor.versions_of_frame;
        if state.path != path {
            state.path.clone_from(&path);
            state.versions.clear();
        }
        state.asked += 1;
        let asked = state.asked;
        let (Some(path), Some(api)) = (path, self.api(cx)) else {
            return;
        };
        let (space, epoch) = (self.space_id.clone(), self.path_epoch);
        spawn_api(
            &self.app_state,
            cx,
            async move { api.space_versions(&space, &path).await },
            move |this, result, _| {
                let state = &mut this.canvas_editor.versions_of_frame;
                if this.path_epoch == epoch
                    && state.asked == asked
                    && let Ok(versions) = result
                {
                    state.versions = versions;
                }
            },
        );
    }

    #[cfg(all(test, feature = "visual-snapshot"))]
    pub(super) fn look_at_frame_version_number(&mut self, at: usize, cx: &mut Context<Self>) {
        let id = self.canvas_editor.versions_of_frame.versions[at].id.clone();
        self.look_at_frame_version(&id, cx);
    }

    /// Puts a version of the picked frame on the board; the newest one is the file itself.
    fn look_at_frame_version(&mut self, id: &str, cx: &mut Context<Self>) {
        let state = &mut self.canvas_editor.versions_of_frame;
        let place = state.versions.iter().position(|version| version.id == id);
        let version = place.filter(|at| *at > 0).map(|at| &state.versions[at]);
        let (Some(version), Some(path)) = (version.cloned(), state.path.clone()) else {
            state.earlier = None;
            cx.notify();
            return;
        };
        let Some(api) = self.api(cx) else { return };
        let (space, epoch) = (self.space_id.clone(), self.path_epoch);
        let (target, id) = (path.clone(), id.to_owned());
        spawn_api(
            &self.app_state,
            cx,
            async move { api.space_version_text(&space, &target, &id).await },
            move |this, result, _| {
                if this.path_epoch != epoch {
                    return;
                }
                match result {
                    Ok(text) => {
                        this.canvas_editor.versions_of_frame.earlier = Some(Earlier {
                            path,
                            version,
                            text,
                        });
                    }
                    Err(err) => this.canvas_editor.error = Some(err.message),
                }
            },
        );
    }

    /// Writes the version on the board into the frame's file. Undo goes back from it.
    pub(super) fn restore_frame_version(&mut self, cx: &mut Context<Self>) {
        let Some(earlier) = self.canvas_editor.versions_of_frame.earlier.take() else {
            return;
        };
        let next = Snapshot {
            source: earlier.text,
            layer: None,
        };
        self.live.let_go();
        self.canvas_editor.history.part();
        if let Err(error) = self.change_canvas(&earlier.path, next, true, cx) {
            self.canvas_editor.error = Some(error);
        }
        cx.notify();
    }

    /// The History button, once the picked frame has a version to go back to.
    pub(super) fn frame_history(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = &self.canvas_editor.versions_of_frame;
        (state.versions.len() > 1).then(|| {
            history_menu(
                state
                    .path
                    .as_deref()
                    .is_some_and(|path| state.earlier_text(path).is_some()),
                |this| {
                    let state = &this.canvas_editor.versions_of_frame;
                    let earlier = state.earlier.as_ref();
                    let earlier = earlier.filter(|e| state.path.as_ref() == Some(&e.path));
                    (&state.versions, earlier.map(|e| &e.version))
                },
                Self::look_at_frame_version,
                cx,
            )
        })
    }

    pub(super) fn frame_version_notice(
        &self,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let earlier = self.canvas_editor.versions_of_frame.earlier.as_ref()?;
        let label = version_label(&earlier.version, self, cx);
        let actions = vec![
            ghost_button("file-version-close")
                .label("Back to Now")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.canvas_editor.versions_of_frame.close();
                    cx.notify();
                }))
                .into_any_element(),
            ghost_button("file-version-restore")
                .label("Restore This Version")
                .on_click(cx.listener(|this, _, _, cx| this.restore_frame_version(cx)))
                .into_any_element(),
        ];
        let said = format!("Earlier version of {}: {label}", file_stem(&earlier.path));
        Some(notice_line(said, false, actions, rush))
    }
}
