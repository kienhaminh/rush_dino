//! The panel at a file page's side: the file's team chat, or a canvas's properties.

use gpui::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{Icon, h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use super::canvas::Panel;
use super::feed::{COLUMN_INSET, FileChat, GroupFeed};
use super::{FileKind, FilePage, spawn_api};
use crate::models::spaces::PendingCheck;
use crate::state::AppState;
use crate::theme::menu::{DropdownMenu as _, Menu, MenuItem};
use crate::theme::{KeyboardStop as _, TypeScale as _};
use crate::theme::{RushTheme, TYPE_MICRO, ghost_button, section_heading};
use crate::views::chat::avatar::render_bot_avatar;

/// The team chat's width.
pub(super) const TEAM_WIDTH: f32 = 340.0;
/// Faces in the chat's header before the rest go uncounted.
const FACES: usize = 4;

impl FilePage {
    /// The chat of the file's team, which learns its group once the server answers.
    pub(super) fn team_chat(
        app_state: &Entity<AppState>,
        (space, path): (&str, &str),
        kind: FileKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<GroupFeed> {
        let ask = match kind {
            FileKind::Song => "Select a note, lyric or section and ask the team to change it.",
            FileKind::Canvas => "Select a layer and ask the team to change it.",
            FileKind::Slides => {
                "Tell the team what to say, or pick something on a slide to change."
            }
            FileKind::Video => "Ask the team to cut, caption or title this video.",
            FileKind::Table => "Select cells and ask the team to fill, check or sum them up.",
            FileKind::Doc | FileKind::Text => "Ask the team to write, edit or check this file.",
            _ => "Ask the team about this file, or to make something from it.",
        };
        let prompt = if kind == FileKind::Song {
            "Ask the team about this song…"
        } else {
            "Ask the team…"
        };
        let page = cx.entity().downgrade();
        let picked = page.clone();
        let file = FileChat {
            space_id: space.to_owned(),
            path: path.to_owned(),
            ask: ask.into(),
            hold: Box::new(move |cx| {
                let edits = page
                    .read_with(cx, |page, _| page.has_edits_to_save())
                    .unwrap_or_default();
                edits.then(|| "Save your edits before sending them to the team.".into())
            }),
            drop_selection: Box::new(move |cx| {
                let page = picked.clone();
                // The page tells the chat what is picked, and the chat is still busy here.
                cx.defer(move |cx| {
                    let _ = page.update(cx, |page, cx| page.drop_selection(cx));
                });
            }),
        };
        cx.new(|cx| GroupFeed::for_file(app_state.clone(), file, prompt, window, cx))
    }

    /// The bots would work on a version without these edits.
    fn has_edits_to_save(&self) -> bool {
        self.song.dirty() || self.video.dirty() || self.canvas_editor.dirty()
    }

    pub(super) fn has_thread_history(&self) -> bool {
        self.artifact.as_ref().is_some_and(|a| a.thread.is_some())
            && matches!(self.kind, FileKind::Doc | FileKind::Table | FileKind::Text)
            && crate::models::spaces::has_versions(&self.path)
            && !self.document.is_partial()
    }

    fn version_list(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let (versions, shown) = self.artifact_versions();
        if versions.is_empty() {
            return div()
                .px_4()
                .py_3()
                .type_size(crate::theme::TYPE_SECONDARY)
                .text_color(rush.text_muted)
                .child("Saved versions will appear here.")
                .into_any_element();
        }
        div()
            .id("artifact-versions")
            .size_full()
            .overflow_y_scroll()
            .p_2()
            .children(versions.iter().enumerate().map(|(ix, version)| {
                let selected = shown.map_or(ix == 0, |id| id == version.id);
                let label = super::document::version_label(version, self, cx);
                let id = version.id.clone();
                let row = h_flex()
                    .id(("artifact-revision", ix))
                    .w_full()
                    .keyboard_stop()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .type_size(crate::theme::TYPE_SECONDARY)
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .children((ix == 0).then(|| {
                        crate::theme::tag("Current", crate::theme::TagTone::Neutral, &rush)
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| this.look_at_version(&id, cx)));
                crate::theme::pick_row(row, selected, &rush)
            }))
            .into_any_element()
    }

    pub(super) fn render_panel(
        &mut self,
        rush: RushTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let properties = self.kind.holds_frames() && self.canvas_editor.panel == Panel::Properties;
        let content = if properties {
            self.render_canvas_inspector(rush, window, cx)
                .into_any_element()
        } else if let Some(chat) = self.artifact.as_ref().and_then(|a| a.thread.as_ref()) {
            let tabs = self.has_thread_history();
            let history = tabs && self.artifact.as_ref().is_some_and(|a| a.history);
            let page = cx.weak_entity();
            let header = if tabs {
                crate::theme::segmented_control(
                    "artifact-panel",
                    &[(false, "Thread"), (true, "History")],
                    history,
                    &rush,
                    move |history, _, cx| {
                        let _ = page.update(cx, |this, cx| {
                            if let Some(panel) = &mut this.artifact {
                                panel.history = history;
                            }
                            cx.notify();
                        });
                    },
                )
            } else {
                section_heading(div())
                    .text_color(rush.text)
                    .child("Thread")
                    .into_any_element()
            };
            let body = if history {
                self.version_list(rush, cx)
            } else {
                chat.clone().into_any_element()
            };
            return div()
                .size_full()
                .pr_2()
                .pb_2()
                .child(
                    v_flex()
                        .size_full()
                        .bg(rush.canvas)
                        .rounded(crate::theme::RADIUS_SHEET)
                        .overflow_hidden()
                        .border_1()
                        .border_color(rush.hair)
                        .child(
                            h_flex()
                                .h(px(44.))
                                .px_3()
                                .flex_none()
                                .items_center()
                                .border_b_1()
                                .border_color(rush.hair)
                                .child(header),
                        )
                        .child(div().flex_1().min_h_0().child(body)),
                )
                .into_any_element();
        } else {
            self.render_team(rush, cx)
        };
        div()
            .size_full()
            .border_l_1()
            .border_color(rush.hair)
            .bg(rush.canvas)
            .child(content)
            .into_any_element()
    }

    fn render_team(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let detail = self.detail.as_ref();
        let error = self.error.clone().or_else(|| {
            detail
                .is_some_and(|detail| detail.file.group_id.is_none())
                .then(|| {
                    "The team can't work on this file: it is tied to a server folder that is no longer used."
                        .to_owned()
                })
        });
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .h(px(40.0))
                    .flex_shrink_0()
                    .pl(COLUMN_INSET)
                    .pr_2()
                    .items_center()
                    .child(
                        section_heading(div())
                            .flex_1()
                            .text_color(rush.text)
                            .child("Team"),
                    )
                    .children(self.members_menu(rush, cx)),
            )
            .children(
                detail
                    .and_then(|detail| detail.pending_check.as_ref())
                    .map(|check| self.pending_check(check, rush, cx)),
            )
            .children(error.map(|error| {
                div()
                    .px(COLUMN_INSET)
                    .pb_2()
                    .type_size(TYPE_MICRO)
                    .text_color(rush.danger)
                    .child(error)
            }))
            .child(div().flex_1().min_h_0().child(self.team.clone()))
            .into_any_element()
    }

    /// Who is in this file's chat. Every bot is, until the user takes one out here.
    fn members_menu(&self, rush: RushTheme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let team = self.team.read(cx);
        let members = team.members();
        if members.is_empty() {
            return None;
        }
        let lead = team.lead().unwrap_or_default().to_owned();
        let agents = &self.app_state.read(cx).agents;
        let faces = members.iter().take(FACES).map(|id| {
            div().ml(px(-6.0)).child(render_bot_avatar(
                agents.iter().find(|agent| agent.matches_id(id)),
                id,
                20.0,
                cx,
            ))
        });
        let bots: Vec<_> = agents
            .iter()
            .filter(|agent| agent.is_main() || agent.inbox_enabled || members.contains(&agent.id))
            .map(|agent| (agent.id.clone(), agent.name.clone()))
            .collect();
        let team = self.team.downgrade();
        Some(
            ghost_button("file-members")
                .tooltip("Bots in this chat")
                .child(
                    h_flex()
                        .pl(px(6.0))
                        .gap_1()
                        .items_center()
                        .child(h_flex().children(faces))
                        .child(
                            Icon::new(KitIcon::ChevronDown)
                                .size(crate::theme::ICON_SM)
                                .text_color(rush.icon),
                        ),
                )
                .dropdown_menu(move |menu: Menu, _, _| {
                    bots.iter().fold(menu, |menu, (id, name)| {
                        let here = members.contains(id);
                        let (team, id) = (team.clone(), id.clone());
                        menu.item(
                            MenuItem::new(name.clone())
                                .checked(here)
                                .disabled(id == lead)
                                .on_click(move |_, _, cx| {
                                    let _ =
                                        team.update(cx, |team, cx| team.set_member(&id, !here, cx));
                                }),
                        )
                    })
                })
                .into_any_element(),
        )
    }

    /// A check a bot asked this computer for, which waits for it.
    fn pending_check(
        &self,
        check: &PendingCheck,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let job = check.id.clone();
        h_flex()
            .px(COLUMN_INSET)
            .gap_1()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child(check.label()),
            )
            .child(
                crate::theme::cancel_button("cancel-local-check")
                    .on_click(cx.listener(move |this, _, _, cx| this.cancel_check(&job, cx))),
            )
            .into_any_element()
    }

    fn cancel_check(&mut self, job: &str, cx: &mut Context<Self>) {
        let Some(api) = self.api(cx) else { return };
        let (space, job) = (self.space_id.clone(), job.to_owned());
        spawn_api(
            &self.app_state,
            cx,
            async move { api.cancel_local_check(&space, &job).await },
            |this, result, cx| match result {
                Ok(_) => this.refresh(cx),
                Err(err) => this.error = Some(err.message),
            },
        );
    }
}

#[cfg(all(test, feature = "visual-snapshot"))]
mod tests {
    use gpui::TestAppContext;

    use super::*;
    use crate::views::composer::{Composer, ComposerEvent};

    // Failure cases: a message carries a section the user never picked, only because the editor
    // opens on one; or dismissing it in the chat box leaves it on the page's side and it returns.
    #[gpui::test]
    fn composer_selection_only_tracks_explicit_pick_and_clears_on_drop(cx: &mut TestAppContext) {
        let app_state = cx.update(|cx| {
            gpui_component::init(cx);
            crate::theme::init_theme(cx);
            cx.new(|_| AppState::new_idle())
        });
        let (page, cx) = cx.add_window_view(|window, cx| {
            let kind = FileKind::Song;
            FilePage::new(
                app_state,
                "space".into(),
                "Rain.song".into(),
                kind,
                window,
                cx,
            )
        });
        let composer: Entity<Composer> =
            page.read_with(cx, |page, cx| page.team.read(cx).composer().clone());
        let selected = |cx: &gpui::VisualTestContext| {
            composer.read_with(cx, |c, _| c.selection().map(|picked| picked.label.clone()))
        };
        page.update(cx, |page, cx| {
            let song = serde_json::json!({"format": "rushdino.song", "version": 1, "title": "Rain",
                "key": "Am", "meter": "4/4", "tempo": 84, "notes": [], "chords": [], "tracks": [],
                "sections": [{"name": "Verse", "startBar": 1, "bars": 4}]});
            page.song
                .load_fixture(serde_json::from_value(song).unwrap());
            page.sync_selection(cx);
        });
        assert_eq!(selected(cx), None);

        page.update(cx, |page, cx| page.pick_line(0, None, cx));
        assert_eq!(selected(cx).as_deref(), Some("Verse, bars 1–4"));

        composer.update(cx, |_, cx| cx.emit(ComposerEvent::DropSelection));
        cx.run_until_parked();
        assert_eq!(selected(cx), None);
        page.update(cx, |page, cx| page.sync_selection(cx));
        assert_eq!(selected(cx), None);
    }
}
