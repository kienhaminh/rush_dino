//! Operator-created group chats and their membership.
mod details;
pub mod feed;

use crate::client::ApiError;
use crate::state::{AppState, NavSection};
use crate::theme::{
    self, ActiveRushTheme as _, TYPE_BODY, TYPE_SECONDARY, field_control, form_field, ghost_button,
    primary_button, secondary_button,
};
use crate::views::chat::avatar::{
    STACK_OVERLAP_SHARE, render_bot_avatar, render_stacked_bot_avatar,
};
use gpui::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable, Icon, IconName, h_flex,
    input::{Input, InputState},
    v_flex,
};
use serde::Deserialize;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Member {
    id: String,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Group {
    id: String,
    title: String,
    lead: String,
    #[serde(default)]
    space_id: Option<String>,
    members: Vec<Member>,
}
#[derive(Deserialize)]
struct GroupList {
    items: Vec<Group>,
}

pub struct GroupsView {
    app_state: Entity<AppState>,
    groups: Option<Result<Vec<Group>, String>>,
    selected: Option<String>,
    feeds: HashMap<String, Entity<feed::GroupFeed>>,
    editing: bool,
    inspector: bool,
    board: bool,
    title: Entity<InputState>,
    members: HashSet<String>,
    lead: Option<String>,
    space: Option<String>,
    error: Option<String>,
    saving: bool,
    loading: bool,
    generation: u64,
    connection: u64,
    _poll: Task<()>,
    _state_sub: Subscription,
}

impl GroupsView {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Group name"));
        let connection = app_state.read(cx).connection_generation;
        let sub = cx.observe(&app_state, |this, state, cx| {
            let (connection, on_groups, ready) = {
                let s = state.read(cx);
                (
                    s.connection_generation,
                    s.active_section == NavSection::Groups,
                    s.server_status.is_ready(),
                )
            };
            if connection != this.connection {
                this.connection = connection;
                this.generation = this.generation.wrapping_add(1);
                this.groups = None;
                this.selected = None;
                this.feeds.clear();
                this.inspector = false;
                this.board = false;
                this.editing = false;
                this.saving = false;
                this.loading = false;
                this.error = None;
            }
            let active = on_groups && !this.editing;
            for (id, feed) in &this.feeds {
                feed.update(cx, |feed, cx| {
                    feed.set_active(active && this.selected.as_ref() == Some(id), cx)
                });
            }
            let should_load = ready && this.groups.is_none() && !this.loading;
            if should_load {
                this.reload(cx);
            }
            cx.notify();
        });
        let poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                if this
                    .update(cx, |view, cx| {
                        if view.app_state.read(cx).server_status.is_ready()
                            && !view.loading
                            && !view.saving
                        {
                            view.reload(cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            app_state,
            groups: None,
            selected: None,
            feeds: HashMap::new(),
            editing: false,
            inspector: false,
            board: false,
            title,
            members: HashSet::new(),
            lead: None,
            space: None,
            error: None,
            saving: false,
            loading: false,
            generation: 0,
            connection,
            _poll: poll,
            _state_sub: sub,
        }
    }
    fn run<T: Send + 'static>(
        &self,
        cx: &mut Context<Self>,
        fut: impl std::future::Future<Output = Result<T, ApiError>> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<T, ApiError>, &mut Context<Self>) + 'static,
    ) {
        let rt = self.app_state.read(cx).runtime().clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        rt.spawn(async move {
            let _ = tx.send(fut.await);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(result) = rx.await {
                let _ = this.update(cx, |view, cx| {
                    done(view, result, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }
    fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        self.loading = true;
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.run(
            cx,
            async move { api.get::<GroupList>("/api/groups").await },
            move |view, result, _| {
                if view.generation != generation {
                    return;
                }
                view.loading = false;
                match result {
                    Ok(list) => {
                        view.groups = Some(Ok(list.items));
                    }
                    Err(e) => {
                        if !matches!(view.groups, Some(Ok(_))) {
                            view.groups = Some(Err(e.message));
                        }
                    }
                }
            },
        );
    }
    fn start_form(&mut self, group: Option<Group>, window: &mut Window, cx: &mut Context<Self>) {
        let title = group.as_ref().map(|g| g.title.as_str()).unwrap_or("");
        self.title
            .update(cx, |input, cx| input.set_value(title, window, cx));
        self.members = group
            .as_ref()
            .map(|g| g.members.iter().map(|m| m.id.clone()).collect())
            .unwrap_or_default();
        self.lead = group.as_ref().map(|g| g.lead.clone());
        if group.is_none()
            && let Some(main) = self.app_state.read(cx).agents.iter().find(|a| a.is_main)
        {
            self.lead = Some(main.id.clone());
            self.members.insert(main.id.clone());
        }
        self.space = group.and_then(|g| g.space_id);
        self.editing = true;
        self.error = None;
        cx.notify();
    }
    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let title = self.title.read(cx).value().trim().to_owned();
        let Some(lead) = self.lead.clone().filter(|id| self.members.contains(id)) else {
            self.error = Some("Choose a lead from the group members.".into());
            cx.notify();
            return;
        };
        if title.is_empty() {
            self.error = Some("Enter a group name.".into());
            cx.notify();
            return;
        }
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let existing = self
            .selected
            .as_ref()
            .and_then(|id| self.list().iter().find(|g| &g.id == id))
            .cloned();
        let members: Vec<_> = self.members.iter().cloned().collect();
        let (method, path, body) = if let Some(group) = existing {
            let old: HashSet<_> = group.members.iter().map(|m| m.id.clone()).collect();
            let add: Vec<_> = self.members.difference(&old).cloned().collect();
            let remove: Vec<_> = old.difference(&self.members).cloned().collect();
            (
                reqwest::Method::PATCH,
                format!("/api/groups/{}", group.id),
                json!({"title":title,"lead":lead,"add":add,"remove":remove,"spaceId":self.space.clone().unwrap_or_default()}),
            )
        } else {
            (
                reqwest::Method::POST,
                "/api/groups".to_owned(),
                json!({"title":title,"lead":lead,"members":members,"spaceId":self.space}),
            )
        };
        self.saving = true;
        self.error = None;
        self.generation = self.generation.wrapping_add(1);
        self.loading = false;
        let generation = self.generation;
        self.run(
            cx,
            async move { api.send_json::<Group>(method, &path, Some(&body)).await },
            move |view, result, cx| {
                if view.generation != generation {
                    return;
                }
                view.saving = false;
                match result {
                    Ok(group) => {
                        if view.selected.is_none() {
                            view.inspector = false;
                            view.board = false;
                        }
                        view.selected = Some(group.id);
                        view.editing = false;
                        view.reload(cx);
                    }
                    Err(e) => view.error = Some(e.message),
                }
            },
        );
    }
    fn list(&self) -> &[Group] {
        match &self.groups {
            Some(Ok(groups)) => groups,
            _ => &[],
        }
    }
    pub fn render_sidebar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let rush = *cx.rush_theme();
        let rows = self.list().to_vec();
        v_flex()
            .w_full()
            .px_2()
            .flex_shrink_0()
            .child(
                h_flex()
                    .h(px(32.))
                    .pl_2()
                    .items_center()
                    .justify_between()
                    .child(theme::section_label("Groups", &rush))
                    .child(
                        theme::icon_button("group-new")
                            .w(px(24.))
                            .h(px(24.))
                            .p_0()
                            .tooltip("New group")
                            .child(Icon::new(IconName::Plus).size(px(14.)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                if this.saving {
                                    return;
                                }
                                this.selected = None;
                                this.app_state
                                    .update(cx, |s, cx| s.navigate(NavSection::Groups, cx));
                                this.start_form(None, window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .id("group-sidebar-list")
                    .max_h(px(150.))
                    .overflow_y_scroll()
                    .children(rows.into_iter().map(|g| {
                        let id = g.id.clone();
                        let selected = self.selected.as_deref() == Some(id.as_str())
                            && self.app_state.read(cx).active_section == NavSection::Groups
                            && !self.editing;
                        let agents = &self.app_state.read(cx).agents;
                        let color = if selected {
                            rush.selection
                        } else {
                            rush.chrome
                        };
                        let portraits = h_flex().items_center().flex_shrink_0().children(
                            g.members.iter().take(3).enumerate().map(|(index, member)| {
                                let agent = agents.iter().find(|a| a.id == member.id);
                                div()
                                    .flex()
                                    .when(index > 0, |v| v.ml(px(-18. * STACK_OVERLAP_SHARE)))
                                    .child(render_stacked_bot_avatar(
                                        agent, &member.id, 18., color, cx,
                                    ))
                            }),
                        );
                        h_flex()
                            .items_center()
                            .gap_2()
                            .id(format!("group-row-{}", g.id))
                            .h(px(30.))
                            .px_2()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .text_size(TYPE_BODY)
                            .text_color(rush.text)
                            .when(selected, |row| row.bg(rush.selection))
                            .when(!selected, |row| row.hover(move |s| s.bg(rush.fill)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.saving {
                                    return;
                                }
                                this.selected = Some(id.clone());
                                this.board = false;
                                this.editing = false;
                                this.error = None;
                                this.app_state
                                    .update(cx, |s, cx| s.navigate(NavSection::Groups, cx));
                                cx.notify();
                            }))
                            .child(portraits)
                            .child(div().flex_1().min_w_0().truncate().child(g.title))
                    })),
            )
            .into_any_element()
    }
    fn form(&self, cx: &mut Context<Self>) -> AnyElement {
        let rush = *cx.rush_theme();
        let agents = self.app_state.read(cx).agents.clone();
        let spaces = self.app_state.read(cx).spaces.list.clone();
        v_flex()
            .id("group-form")
            .w_full()
            .max_w(px(560.))
            .mx_auto()
            .h_full()
            .gap_3()
            .p_6()
            .overflow_y_scroll()
            .child(theme::page_title(div().child(if self.selected.is_some() {
                "Edit group"
            } else {
                "New group"
            })))
            .child(form_field(
                "Name",
                field_control(Input::new(&self.title)),
                &rush,
            ))
            .child(theme::section_heading(div().child("Members")))
            .child(
                div()
                    .text_size(TYPE_SECONDARY)
                    .text_color(rush.text_muted)
                    .child("Mentions take priority; otherwise, replies address the original author. Other messages invite up to four relevant bots."),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(Icon::new(gpui_kit_assets::IconName::User).size(px(24.)))
                    .child(div().flex_1().child("You"))
                    .child(div().text_size(TYPE_SECONDARY).text_color(rush.text_muted).child("Member")),
            )
            .children(agents.into_iter().map(|agent| {
                let id = agent.id.clone();
                let is_member = self.members.contains(&id);
                let is_lead = self.lead.as_deref() == Some(id.as_str());
                let lead_id = id.clone();
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(render_bot_avatar(Some(&agent), &id, 24., cx))
                    .child(div().flex_1().truncate().child(agent.name))
                    .child(
                        secondary_button(format!("member-{id}"))
                            .label(if is_member { "Remove" } else { "Add" })
                            .disabled(self.saving)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.members.insert(id.clone()) {
                                    this.members.remove(&id);
                                    if this.lead.as_ref() == Some(&id) {
                                        this.lead = None;
                                    }
                                } else if this.lead.is_none() {
                                    this.lead = Some(id.clone());
                                }
                                cx.notify();
                            })),
                    )
                    .when(is_member, |row| {
                        row.child(
                            secondary_button(format!("lead-{lead_id}"))
                                .label(if is_lead { "Lead" } else { "Make lead" })
                                .disabled(self.saving || is_lead)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.lead = Some(lead_id.clone());
                                    cx.notify();
                                })),
                        )
                    })
            }))
            .child(div().text_size(TYPE_SECONDARY).child("Space (optional)"))
            .child(
                secondary_button("group-space-none")
                    .label(if self.space.is_none() {
                        "No Space ✓"
                    } else {
                        "No Space"
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.space = None;
                        cx.notify();
                    })),
            )
            .children(spaces.into_iter().map(|space| {
                let id = space.id;
                let selected = self.space.as_ref() == Some(&id);
                secondary_button(format!("space-{id}"))
                    .label(if selected {
                        format!("{} ✓", space.name)
                    } else {
                        space.name
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.space = Some(id.clone());
                        cx.notify();
                    }))
            }))
            .when_some(self.error.as_deref(), |view, error| {
                view.child(theme::error_line(error, &rush))
            })
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        ghost_button("group-cancel")
                            .label("Cancel")
                            .disabled(self.saving)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.editing = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        primary_button("group-save")
                            .label(if self.saving {
                                "Saving…"
                            } else if self.selected.is_some() {
                                "Save changes"
                            } else {
                                "Create group"
                            })
                            .disabled(self.saving)
                            .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                    ),
            )
            .into_any_element()
    }
}
impl Render for GroupsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let active = self.app_state.read(cx).active_section == NavSection::Groups && !self.editing;
        // The app may restore the Groups section before the roster has arrived.
        if active && self.selected.is_none() {
            self.selected = self.list().first().map(|g| g.id.clone());
        }
        for (id, feed) in &self.feeds {
            feed.update(cx, |feed, cx| {
                feed.set_active(active && self.selected.as_ref() == Some(id), cx)
            });
        }
        let content: AnyElement = if self.editing {
            self.form(cx)
        } else if let Some(id) = self.selected.clone() {
            let feed = self
                .feeds
                .entry(id.clone())
                .or_insert_with(|| {
                    cx.new(|cx| {
                        feed::GroupFeed::new(self.app_state.clone(), id.clone(), window, cx)
                    })
                })
                .clone();
            let group = self.list().iter().find(|g| g.id == id).cloned();
            let compact = window.viewport_size().width < px(1020.);
            let show_details = self.inspector && !self.board && group.is_some();
            feed.update(cx, |view, cx| view.set_layout(self.board, show_details, cx));
            let header = if self.board {
                h_flex()
                    .w_full()
                    .h(px(52.))
                    .flex_shrink_0()
                    .items_center()
                    .gap_2()
                    .pl(crate::shell::row_start(
                        px(16.),
                        self.app_state.read(cx),
                        window,
                    ))
                    .pr_4()
                    .child(
                        ghost_button("group-chat-back")
                            .icon(gpui_kit_assets::IconName::ChevronLeft)
                            .label("Chat")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.board = false;
                                cx.notify();
                            })),
                    )
                    .child(theme::toolbar_title(div().truncate()).child("Board"))
                    .into_any_element()
            } else if let Some(group) = group.as_ref() {
                self.group_header(group, window, cx)
            } else {
                div().into_any_element()
            };
            let chat = v_flex()
                .size_full()
                .child(header)
                .child(div().flex_1().min_h_0().w_full().child(feed));
            let panel = group
                .filter(|_| show_details)
                .map(|g| self.group_details(g, compact, cx));
            return h_flex()
                .size_full()
                .when(!compact || !show_details, |v| {
                    v.child(crate::shell::notch::work_area(
                        chat.into_any_element(),
                        rush,
                        self.app_state.read(cx),
                        window,
                    ))
                })
                .children(panel)
                .into_any_element();
        } else {
            let message = match &self.groups {
                Some(Err(e)) => format!("Could not load groups: {e}"),
                Some(Ok(_)) => "Choose a group or create one in the sidebar.".into(),
                None => "Loading groups…".into(),
            };
            v_flex()
                .p_6()
                .child(message)
                .when(matches!(self.groups, Some(Err(_))), |v| {
                    v.child(
                        secondary_button("groups-retry")
                            .label("Try again")
                            .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                    )
                })
                .into_any_element()
        };
        crate::shell::notch::work_area(content, rush, self.app_state.read(cx), window)
    }
}
