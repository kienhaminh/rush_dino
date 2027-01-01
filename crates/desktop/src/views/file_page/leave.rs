//! Leaving a file page: every way out (Back, a folder in the trail, another file, closing the
//! window, quitting) goes through [`FilePage::leave`], which asks about unsaved edits first.

use gpui::{App, Context, EventEmitter, Window};

use super::open::FilePlace;
use super::{FileKind, FilePage};
use crate::models::spaces::file_name;

/// Where the user goes from a file page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Leave {
    /// The page the file was opened from.
    Back,
    /// The folder at this path in My Space.
    Folder(String),
    /// Another file, in this one's place.
    Open(FilePlace),
    /// The window closes.
    Window,
    /// The app quits.
    Quit,
    /// The Space is gone, or the app talks to another server: the page goes quietly.
    Gone,
}

/// The page may go now: nothing unsaved is left, or the user let it go.
pub struct LeaveNow(pub Leave);

impl EventEmitter<LeaveNow> for FilePage {}

impl FilePage {
    /// The Space is gone from a loaded list, or the app now talks to another server.
    pub(super) fn orphaned(&self, cx: &App) -> bool {
        let state = self.app_state.read(cx);
        state.server_identity() != self.connection
            || (state.spaces.loaded
                && state.spaces.list_error.is_none()
                && state.spaces.space(&self.space_id).is_none())
    }

    /// Whether leaving now would lose edits.
    pub fn unsaved(&self, cx: &App) -> bool {
        self.document.dirty(cx)
            || self.song.dirty()
            || self.video.dirty()
            || self.canvas_editor.dirty()
    }

    /// The file changed elsewhere while edits were open, so they can't just be saved over it.
    fn conflicted(&self) -> bool {
        match self.kind {
            FileKind::Song => self.song.has_conflict(),
            FileKind::Video => self.video.has_conflict(),
            FileKind::Canvas | FileKind::Slides => self.canvas_editor.conflict(),
            _ => false,
        }
    }

    /// Leaves for `to`, or asks first while edits are unsaved: save, don't save, or cancel.
    pub fn leave(&mut self, to: Leave, window: &mut Window, cx: &mut Context<Self>) {
        if !self.unsaved(cx) || self.orphaned(cx) {
            cx.emit(LeaveNow(to));
            return;
        }
        // One question at a time, however often ⌘W is pressed.
        if self.asking {
            return;
        }
        self.asking = true;
        let conflicted = self.conflicted();
        let answer = if conflicted {
            window.prompt(
                gpui::PromptLevel::Warning,
                "Discard the local draft?",
                Some("Keep editing to export a draft copy."),
                &["Keep Editing", "Discard Draft"],
                cx,
            )
        } else {
            window.prompt(
                gpui::PromptLevel::Warning,
                &format!("Save changes to {}?", file_name(&self.path)),
                Some("Your changes are lost if you don't save them."),
                &["Save", "Don't Save", "Cancel"],
                cx,
            )
        };
        cx.spawn_in(window, async move |this, cx| {
            let choice = answer.await.ok();
            let _ = this.update(cx, |this, cx| {
                this.asking = false;
                match choice {
                    Some(0) if !conflicted => {
                        this.leaving = Some(to);
                        this.save_contents(cx);
                        // Nothing to write after all (a poll brought the same text in).
                        this.leave_if_saved(cx);
                    }
                    Some(1) => cx.emit(LeaveNow(to)),
                    _ => {}
                }
            });
        })
        .detach();
    }

    /// A save landed: goes on to where the user was headed, once nothing is unsaved.
    pub(super) fn leave_if_saved(&mut self, cx: &mut Context<Self>) {
        if !self.unsaved(cx)
            && let Some(to) = self.leaving.take()
        {
            cx.emit(LeaveNow(to));
        }
    }

    /// A save failed: the user stays with their edits.
    pub(super) fn stay(&mut self) {
        self.leaving = None;
    }
}

#[cfg(all(test, feature = "visual-snapshot"))]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui::{AppContext as _, TestAppContext};

    use super::*;
    use crate::{state::AppState, theme};

    #[gpui::test]
    fn leave_prompts_once_for_unsaved_edits_and_respects_choice(cx: &mut TestAppContext) {
        let app_state = cx.update(|cx| {
            gpui_component::init(cx);
            theme::init_theme(cx);
            cx.new(|_| AppState::new_idle())
        });
        let (page, cx) = cx.add_window_view(|window, cx| {
            FilePage::new(
                app_state,
                "space".into(),
                "Teaser.rdvideo".into(),
                FileKind::Video,
                window,
                cx,
            )
        });
        let left = Rc::new(RefCell::new(Vec::new()));
        let seen = left.clone();
        let _leaving = cx.update(|_, cx| {
            cx.subscribe(&page, move |_, LeaveNow(to), _| {
                seen.borrow_mut().push(to.clone())
            })
        });
        let leave = |cx: &mut gpui::VisualTestContext, to: Leave| {
            page.update_in(cx, |page, window, cx| page.leave(to, window, cx));
            cx.run_until_parked();
        };

        page.update(cx, |page, _| page.video.buffer.dirty = true);
        leave(cx, Leave::Back);
        // A second press while the question is open asks nothing more.
        leave(cx, Leave::Window);
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert!(!cx.has_pending_prompt());
        assert!(left.borrow().is_empty(), "Cancel stays on the page");

        leave(cx, Leave::Folder("Drafts".into()));
        cx.simulate_prompt_answer("Don't Save");
        cx.run_until_parked();
        assert_eq!(*left.borrow(), [Leave::Folder("Drafts".into())]);

        page.update(cx, |page, _| page.video.buffer.dirty = false);
        leave(cx, Leave::Back);
        assert!(!cx.has_pending_prompt(), "nothing to ask about");
        assert_eq!(left.borrow().last(), Some(&Leave::Back));
    }

    #[gpui::test]
    fn leave_with_conflict_prompts_discard_instead_of_save(cx: &mut TestAppContext) {
        let app_state = cx.update(|cx| {
            gpui_component::init(cx);
            theme::init_theme(cx);
            cx.new(|_| AppState::new_idle())
        });
        let (page, cx) = cx.add_window_view(|window, cx| {
            FilePage::new(
                app_state,
                "space".into(),
                "Teaser.rdvideo".into(),
                FileKind::Video,
                window,
                cx,
            )
        });
        page.update_in(cx, |page, window, cx| {
            page.video.buffer.dirty = true;
            page.video.buffer.conflict = true;
            page.leave(Leave::Back, window, cx);
        });
        cx.run_until_parked();
        let (question, _) = cx.pending_prompt().expect("a question");
        assert_eq!(question, "Discard the local draft?");
    }
}
