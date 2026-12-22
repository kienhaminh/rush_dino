//! The panel at a file page's side: the file's team chat, or a canvas's properties.

use gpui::{
    AnyElement, App, Context, IntoElement as _, ParentElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{h_flex, v_flex};

use super::canvas::Panel;
use super::{FileKind, FilePage, matches_file_client_request, spawn_api};
use crate::models::spaces::file_team;
use crate::models::team_thread::timeline;
use crate::models::{AgentSummary, InputRequest, agent_display_name};
use crate::theme::TypeScale as _;
use crate::theme::{RushTheme, TYPE_MICRO, TYPE_SECONDARY, portrait_aura, section_heading};
use crate::views::chat::avatar::{bot_accent, render_bot_avatar};
use crate::views::team_feed::{FeedData, TEAM_INSET, render_feed};

/// The team chat's width.
pub(super) const TEAM_WIDTH: f32 = 340.0;
/// The portrait of the bot that answers first, in a chat nobody has written in.
const PORTRAIT: f32 = 72.0;

impl FilePage {
    fn agents(&self, cx: &App) -> Vec<AgentSummary> {
        self.app_state.read(cx).agents.clone()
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

    /// A chat nobody has written in: who answers, and what can be asked of this kind of file.
    fn render_quiet_team(
        &self,
        agents: &[AgentSummary],
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let main = agents.iter().find(|a| a.matches_id("main"));
        let ask = match self.kind {
            FileKind::Song => "Select a note, lyric or section and ask the team to change it.",
            FileKind::Canvas => "Select a layer and ask the team to change it.",
            FileKind::Video => "Ask the team to cut, caption or title this video.",
            FileKind::Doc | FileKind::Text => "Ask the team to write, edit or check this file.",
            _ => "Ask the team about this file, or to make something from it.",
        };
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_4()
            .px_6()
            .child(portrait_aura(
                render_bot_avatar(main, "main", PORTRAIT, cx),
                px(PORTRAIT),
                bot_accent(main, "main", rush.is_dark).fill,
                &rush,
            ))
            .child(
                v_flex()
                    .max_w(px(260.0))
                    .gap_1()
                    .text_center()
                    .child(
                        section_heading(div())
                            .text_color(rush.text)
                            .child(agent_display_name("main", agents).to_owned()),
                    )
                    .child(
                        div()
                            .type_size(TYPE_SECONDARY)
                            .text_color(rush.text_muted)
                            .child(ask),
                    ),
            )
            .into_any_element()
    }

    fn render_team(&mut self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let agents = self.agents(cx);
        let team = self.detail.as_ref().map(file_team).unwrap_or_default();
        let chat = self.thread.chat();
        let posts = self
            .detail
            .as_ref()
            .map(|d| d.team_messages.clone())
            .unwrap_or_default();
        let entries = timeline(&chat, &posts);
        let requests: Vec<InputRequest> = self
            .thread
            .state
            .as_ref()
            .map(|s| {
                s.pending_input_requests
                    .iter()
                    .filter(|req| {
                        req.computer.is_none()
                            || matches_file_client_request(req, &self.thread.conversation_id)
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        self.client_request_state.retain(
            self.app_state.read(cx).connection_generation,
            self.thread
                .state
                .as_ref()
                .map(|_| self.thread.conversation_id.as_str()),
            &requests,
        );
        let quiet = self.detail.is_some()
            && entries.is_empty()
            && requests.is_empty()
            && !self.working()
            && self.detail.as_ref().is_none_or(|d| d.tasks.is_empty());
        let data = FeedData {
            id: "file-team",
            entries,
            agents: agents.clone(),
            tasks: self
                .detail
                .as_ref()
                .map(|d| d.tasks.clone())
                .unwrap_or_default(),
            requests,
            working: self.working(),
            loaded: self.detail.is_some(),
            // An empty chat draws its own page below.
            empty: String::new(),
        };
        let feed = if quiet {
            self.render_quiet_team(&agents, rush, cx)
        } else {
            render_feed(self, data, rush, cx)
        };
        let avatars = team.iter().take(4).map(|id| {
            div()
                .ml(px(-6.0))
                .child(render_bot_avatar(
                    agents.iter().find(|a| &a.id == id),
                    id,
                    20.0,
                    cx,
                ))
                .into_any_element()
        });
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .h(px(40.0))
                    .flex_shrink_0()
                    .px(TEAM_INSET)
                    .items_center()
                    .child(
                        section_heading(div())
                            .flex_1()
                            .text_color(rush.text)
                            .child("Team"),
                    )
                    .child(h_flex().pl(px(6.0)).children(avatars)),
            )
            .when_some(
                self.detail.as_ref().and_then(|d| d.pending_check.clone()),
                |panel, check| {
                    panel.child(
                        h_flex()
                            .px(TEAM_INSET)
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
                                crate::theme::ghost_button("cancel-local-check")
                                    .label("Cancel")
                                    .on_click(
                                        cx.listener(move |this, _, _, cx| {
                                            let Some(api) = this.api(cx) else {
                                                return;
                                            };
                                            let (space, job) =
                                                (this.space_id.clone(), check.id.clone());
                                            spawn_api(
                                                &this.app_state,
                                                cx,
                                                async move {
                                                    api.cancel_local_check(&space, &job).await
                                                },
                                                |this, result, cx| match result {
                                                    Ok(_) => this.refresh(cx),
                                                    Err(err) => this.error = Some(err.message),
                                                },
                                            );
                                        }),
                                    ),
                            ),
                    )
                },
            )
            .child(div().flex_1().min_h_0().child(feed))
            .child(
                v_flex()
                    .flex_shrink_0()
                    .px(TEAM_INSET)
                    .pt_2()
                    .pb(TEAM_INSET)
                    .gap_1p5()
                    .when_some(self.error.clone(), |this, error| {
                        this.child(
                            div()
                                .px_1()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.danger)
                                .child(error),
                        )
                    })
                    .child(self.composer.clone()),
            )
            .into_any_element()
    }
}
