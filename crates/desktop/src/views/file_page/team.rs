//! The panel at a file page's side: the file's team chat, or a canvas's properties.

use gpui::{
    AnyElement, AppContext as _, Context, Entity, IntoElement as _, ParentElement as _,
    Styled as _, Window, div, px,
};
use gpui_component::{
    Icon, h_flex,
    menu::{DropdownMenu as _, PopupMenu, PopupMenuItem},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use super::canvas::Panel;
use super::{FileKind, FilePage, spawn_api};
use crate::models::spaces::PendingCheck;
use crate::state::AppState;
use crate::theme::TypeScale as _;
use crate::theme::{RushTheme, TYPE_MICRO, ghost_button, section_heading};
use crate::views::chat::avatar::render_bot_avatar;
use crate::views::groups::feed::{COLUMN_INSET, FileChat, GroupFeed};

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
            FileKind::Video => "Ask the team to cut, caption or title this video.",
            FileKind::Doc | FileKind::Text => "Ask the team to write, edit or check this file.",
            _ => "Ask the team about this file, or to make something from it.",
        };
        let prompt = if kind == FileKind::Song {
            "Ask the team about this song…"
        } else {
            "Ask the team…"
        };
        let page = cx.entity().downgrade();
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
        };
        cx.new(|cx| GroupFeed::for_file(app_state.clone(), file, prompt, window, cx))
    }

    /// The bots would work on a version without these edits.
    fn has_edits_to_save(&self) -> bool {
        self.song.dirty() || self.video.dirty || self.canvas_editor.dirty()
    }

    pub(super) fn render_panel(
        &mut self,
        rush: RushTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let content =
            if self.kind == FileKind::Canvas && self.canvas_editor.panel == Panel::Properties {
                self.render_canvas_inspector(rush, window, cx)
                    .into_any_element()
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
                .dropdown_menu(move |menu: PopupMenu, _, _| {
                    bots.iter().fold(menu, |menu, (id, name)| {
                        let here = members.contains(id);
                        let (team, id) = (team.clone(), id.clone());
                        menu.item(
                            PopupMenuItem::new(name.clone())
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
                ghost_button("cancel-local-check")
                    .label("Cancel")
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
