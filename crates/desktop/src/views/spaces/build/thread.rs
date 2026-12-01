//! The Build center: the new session screen, or the open session's header, thread and composer
//! (docs/features/spaces.md, The thread).

use gpui::{
    Anchor, AnyElement, Context, ElementId, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, StatefulInteractiveElement as _, Styled, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, IconName, Sizable as _, button::ButtonVariants as _, h_flex,
    input::Textarea,
    menu::{DropdownMenu as _, PopupMenuItem},
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use super::BuildSpaceView;
use super::sidebar::status_dot;
use crate::models::space_build::{
    BuildAgentMessage, BuildPullRequestStatus, pull_request_facts, recent_projects, result_index,
    run_active, status_label, status_tone, timeline,
};
use crate::models::{AgentSummary, BotTask, InputRequest};
use crate::shell::{WINDOW_HEADER_HEIGHT, window_drag};
use crate::theme::{
    RADIUS_LG, RADIUS_PILL, RushTheme, TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY, ghost_button,
    icon_button, secondary_button,
};

use crate::views::spaces::mission_feed::{FeedData, THREAD_MAX_WIDTH, render_feed};

impl BuildSpaceView {
    pub(crate) fn render_center(
        &mut self,
        rush: RushTheme,
        floating: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let has_session = self.app_state.read(cx).space_pages.build.open_session_id().is_some();
        let header = self.render_header(rush, floating, cx);
        let body = if has_session {
            self.render_feed(rush, window, cx)
        } else {
            self.render_new_session(rush, cx)
        };
        v_flex()
            .size_full()
            .child(header)
            .child(div().flex_1().min_h_0().child(body))
            .child(self.render_composer(rush, cx))
            .into_any_element()
    }

    fn render_header(&self, rush: RushTheme, floating: bool, cx: &mut Context<Self>) -> AnyElement {
        let page = &self.app_state.read(cx).space_pages.build;
        let session = page.open_session().cloned();
        let (title, subtitle, status) = match &session {
            Some(s) => {
                let project = page
                    .detail
                    .as_ref()
                    .and_then(|d| d.project.as_ref().map(|p| p.name.clone()))
                    .or_else(|| s.project_name.clone())
                    .unwrap_or_default();
                let branch = s.branch_name.clone().unwrap_or_else(|| "no branch".to_owned());
                let folder = s.worktree_path.clone().unwrap_or_else(|| s.repo_path.clone());
                (
                    s.title.clone(),
                    format!("{project} · {branch} · {folder}"),
                    Some(s.status.clone()),
                )
            }
            None => (
                "New session".to_owned(),
                page.new_session_project().map(|r| r.name.clone()).unwrap_or_default(),
                None,
            ),
        };
        let panel_hidden = session.is_some() && (!self.panel_open || floating);
        window_drag(div().id("build-thread-header"))
            .h(WINDOW_HEADER_HEIGHT)
            .flex_shrink_0()
            .px(px(20.0))
            .flex()
            .items_center()
            .gap_3()
            .border_b_1()
            .border_color(rush.hair)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(TYPE_BODY)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rush.text)
                                    .child(title),
                            )
                            .when_some(status, |this, status| {
                                let tone = status_tone(&status);
                                this.children(status_dot(tone, &rush)).child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(TYPE_MICRO)
                                        .text_color(rush.text_muted)
                                        .child(status_label(&status)),
                                )
                            }),
                    )
                    .when(!subtitle.is_empty(), |this| {
                        this.child(
                            div()
                                .truncate()
                                .font_family(crate::fonts::MONO_FONT_FAMILY)
                                .text_size(TYPE_MICRO)
                                .text_color(rush.text_subtle)
                                .child(subtitle),
                        )
                    }),
            )
            .when(panel_hidden, |this| {
                this.child(
                    icon_button("build-show-panel")
                        .tooltip("Show session panel")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.panel_open = true;
                            this.load_tab(cx);
                            cx.notify();
                        }))
                        .child(Icon::new(KitIcon::PanelRight).size(px(16.0))),
                )
            })
            .into_any_element()
    }

    /// The new session screen: recent projects, where it runs, and a folder to add.
    fn render_new_session(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let page = &self.app_state.read(cx).space_pages.build;
        if !page.loaded {
            return centered_note(rush).child("Loading Build…").into_any_element();
        }
        if let Some(err) = page.error.clone().filter(|_| page.repos.is_empty() && page.sessions.is_empty()) {
            return centered_note(rush)
                .gap_3()
                .child(div().text_color(rush.danger).child(err))
                .child(secondary_button("build-retry").label("Try again").on_click(cx.listener(|this, _, _, cx| {
                    this.app_state.update(cx, |s, cx| s.load_build(cx));
                })))
                .into_any_element();
        }
        let recent = recent_projects(&page.repos);
        let selected = page.new_session_project().map(|r| r.id.clone());
        let review = page.review_pending.clone();
        let review_name = review.as_ref().and_then(|p| {
            page.repos.iter().find(|r| r.id == p.repo_id).map(|r| r.name.clone())
        });
        let busy = page.busy;

        let rows: Vec<AnyElement> = recent
            .iter()
            .map(|repo| {
                let id = repo.id.clone();
                let is_selected = selected.as_deref() == Some(repo.id.as_str());
                h_flex()
                    .id(ElementId::Name(format!("build-recent-{}", repo.id).into()))
                    .h(px(34.0))
                    .px_3()
                    .gap_2p5()
                    .text_size(TYPE_SECONDARY)
                    .cursor_pointer()
                    .when(is_selected, |this| this.bg(rush.fill))
                    .hover(|s| s.bg(rush.fill))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let id = id.clone();
                        this.app_state.update(cx, |s, cx| s.build_start_new(Some(id), cx));
                    }))
                    .child(Icon::new(KitIcon::Folder).size(px(16.0)).text_color(rush.icon))
                    .child(div().flex_1().min_w_0().truncate().text_color(rush.text).child(repo.name.clone()))
                    .when(is_selected, |this| {
                        this.child(Icon::new(IconName::Check).size(px(15.0)).text_color(rush.icon))
                    })
                    .into_any_element()
            })
            .collect();

        let card = v_flex()
            .w_full()
            .rounded(RADIUS_LG)
            .border_1()
            .border_color(rush.hair)
            .bg(rush.canvas)
            .overflow_hidden()
            .when(rows.is_empty(), |this| {
                this.child(
                    div()
                        .px_3()
                        .py_2p5()
                        .text_size(TYPE_SECONDARY)
                        .text_color(rush.text_muted)
                        .child("No projects yet. Choose a folder to start."),
                )
            })
            .when(!rows.is_empty(), |this| this.child(v_flex().py_1().children(rows)))
            .child(
                h_flex()
                    .h(px(40.0))
                    .px_3()
                    .gap_2p5()
                    .border_t_1()
                    .border_color(rush.hair)
                    .text_size(TYPE_SECONDARY)
                    .text_color(rush.text_muted)
                    .child(Icon::new(KitIcon::Laptop).size(px(16.0)).text_color(rush.icon))
                    .child("This computer"),
            );

        let choose = h_flex()
            .id("build-choose-folder")
            .h(px(40.0))
            .px_3()
            .gap_2p5()
            .rounded(RADIUS_LG)
            .border_1()
            .border_color(rush.hair)
            .text_size(TYPE_SECONDARY)
            .text_color(rush.text)
            .cursor_pointer()
            .hover(|s| s.bg(rush.fill))
            .on_click(cx.listener(|this, _, window, cx| this.open_dialog(window, cx)))
            .child(Icon::new(KitIcon::FolderPlus).size(px(16.0)).text_color(rush.icon))
            .child("Choose a folder to work in");

        div()
            .id("build-new-session")
            .size_full()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(320.0))
                    .mx_auto()
                    .py(px(64.0))
                    .gap_2p5()
                    .child(card)
                    .child(choose)
                    .when_some(review, |this, _| {
                        let name = review_name.unwrap_or_else(|| "this project".to_owned());
                        this.child(
                            v_flex()
                                .mt_2()
                                .p_4()
                                .gap_3()
                                .rounded(RADIUS_LG)
                                .bg(rush.attention_surface)
                                .text_size(TYPE_SECONDARY)
                                .text_color(rush.text)
                                .child(div().font_weight(FontWeight::MEDIUM).child(format!("Check {name} before it gets a worktree")))
                                .child(div().text_color(rush.text_muted).child(
                                    "A removed session worked in this folder directly, so its bots could write the repository's .git. Check .git/config, .git/hooks and .git/info/attributes, then confirm.",
                                ))
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .child(
                                            secondary_button("build-review-confirm")
                                                .label("Confirm and start")
                                                .disabled(busy)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.app_state.update(cx, |s, cx| s.build_confirm_review(cx));
                                                })),
                                        )
                                        .child(
                                            ghost_button("build-review-cancel")
                                                .label("Cancel")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.app_state.update(cx, |s, cx| s.build_cancel_review(cx));
                                                })),
                                        ),
                                ),
                        )
                    }),
            )
            .into_any_element()
    }

    fn render_feed(&mut self, rush: RushTheme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let state = self.app_state.read(cx);
        let page = &state.space_pages.build;
        let agents: Vec<AgentSummary> = state.agents.clone();
        let tasks: Vec<BotTask> = page.detail.as_ref().map(|d| d.tasks.clone()).unwrap_or_default();
        let posts: Vec<BuildAgentMessage> =
            page.detail.as_ref().map(|d| d.team_messages.clone()).unwrap_or_default();
        let chat = page.thread.chat();
        let entries = timeline(&chat, &posts);
        let working = run_active(page.thread.state.as_ref(), page.open_session());
        let facts = match page.git.ready().map(|g| &g.pull_request) {
            Some(BuildPullRequestStatus::Found { pr }) => pull_request_facts(pr),
            _ => Vec::new(),
        };
        let result = result_index(&entries, working).map(|ix| (ix, facts));
        let requests: Vec<InputRequest> =
            page.thread.state.as_ref().map(|s| s.pending_input_requests.clone()).unwrap_or_default();
        let data = FeedData {
            id: "build",
            entries,
            agents,
            tasks,
            requests,
            working,
            result,
            loaded: page.detail.is_some(),
            empty: "No messages yet.",
        };
        render_feed(self, data, Vec::new(), rush, window, cx)
    }

    fn render_composer(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let state = self.app_state.read(cx);
        let page = &state.space_pages.build;
        let new_thread = page.open_session_id().is_none();
        let running = !new_thread && run_active(page.thread.state.as_ref(), page.open_session());
        let has_text = !self.composer.read(cx).value().trim().is_empty();
        let ready = state.server_status.is_ready();
        let can_send = has_text && !page.busy && ready && (!new_thread || page.new_session_project().is_some());
        let error = page.action_error.clone();
        let chip = new_thread.then(|| self.project_chip(rush, cx));

        v_flex()
            .flex_shrink_0()
            .px(px(24.0))
            .pb(px(16.0))
            .pt_2()
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(THREAD_MAX_WIDTH))
                    .mx_auto()
                    .gap_2()
                    .when_some(error, |this, err| {
                        this.child(
                            div().px_1().text_size(TYPE_SECONDARY).text_color(rush.danger).child(err),
                        )
                    })
                    .child(
                        v_flex()
                            .gap_2()
                            .px_3()
                            .pt_3()
                            .pb(px(10.0))
                            .rounded(px(20.0))
                            .border_1()
                            .border_color(rush.hair)
                            .bg(rush.surface)
                            .child(
                                div().text_size(TYPE_BODY).text_color(rush.text).child(
                                    Textarea::new(&self.composer).appearance(false).bordered(false),
                                ),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .children(chip)
                                    .when(running, |this| {
                                        this.child(
                                            div()
                                                .text_size(TYPE_MICRO)
                                                .text_color(rush.text_subtle)
                                                .child("Sending steers the running turn"),
                                        )
                                    })
                                    .child(
                                        div().ml_auto().child(
                                            gpui_component::button::Button::new("build-send")
                                                .primary()
                                                .w(px(28.0))
                                                .h(px(28.0))
                                                .p_0()
                                                .rounded(RADIUS_PILL)
                                                .tooltip(if running { "Steer" } else { "Send" })
                                                .disabled(!can_send)
                                                .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))
                                                .child(Icon::new(IconName::ArrowUp).size(px(15.0))),
                                        ),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// The composer's project chip on the new session screen: shows and switches the project.
    fn project_chip(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let page = &self.app_state.read(cx).space_pages.build;
        let selected = page.new_session_project().cloned();
        let recent = recent_projects(&page.repos);
        let this = cx.entity();
        ghost_button("build-project-chip")
            .small()
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(Icon::new(KitIcon::Folder).size(px(14.0)).text_color(rush.icon))
                    .child(
                        div()
                            .max_w(px(200.0))
                            .truncate()
                            .child(selected.as_ref().map_or("Choose folder".to_owned(), |r| r.name.clone())),
                    )
                    .child(Icon::new(IconName::ChevronDown).size(px(12.0)).text_color(rush.icon)),
            )
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |mut menu, _, _| {
                menu = menu.min_w(px(208.0));
                for repo in &recent {
                    let this = this.clone();
                    let id = repo.id.clone();
                    menu = menu.item(
                        PopupMenuItem::new(repo.name.clone())
                            .checked(selected.as_ref().is_some_and(|s| s.id == repo.id))
                            .on_click(move |_, _, cx| {
                                let id = id.clone();
                                this.update(cx, |view, cx| {
                                    view.app_state.update(cx, |s, cx| s.build_start_new(Some(id), cx));
                                });
                            }),
                    );
                }
                let this = this.clone();
                menu.separator().item(PopupMenuItem::new("Choose a folder…").on_click(move |_, window, cx| {
                    this.update(cx, |view, cx| view.open_dialog(window, cx));
                }))
            })
            .into_any_element()
    }
}

/// A quiet centered line for the page's loading and error states.
fn centered_note(rush: RushTheme) -> gpui::Div {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .p_6()
        .text_size(TYPE_SECONDARY)
        .text_color(rush.text_muted)
}
