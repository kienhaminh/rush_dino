//! Operator-created group chats and their membership.
mod details;
mod editor;
pub mod feed;
mod round;

/// What the Groups page shows in a capture, in place of what the server would answer.
#[cfg(feature = "visual-snapshot")]
pub mod snapshot {
    use std::cell::RefCell;

    use serde_json::Value;

    thread_local! {
        static FIXTURE: RefCell<Option<Value>> = const { RefCell::new(None) };
    }

    /// `{"groups": [...], "chat": {...}, "details": true}`: the first group is open, its chat
    /// is the server's answer for one group. `None` clears it.
    pub fn set(fixture: Option<Value>) {
        FIXTURE.with(|f| *f.borrow_mut() = fixture);
    }

    pub(super) fn current() -> Option<Value> {
        FIXTURE.with(|f| f.borrow().clone())
    }
}

use crate::client::ApiError;
use crate::state::{AppState, NavSection};
use crate::theme::{self, ActiveRushTheme as _, TYPE_BODY, ghost_button, secondary_button};
use crate::views::chat::avatar::{
    STACK_OVERLAP_SHARE, render_bot_avatar, render_stacked_bot_avatar,
};
use gpui::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{Icon, h_flex, v_flex};
use serde::Deserialize;
use std::collections::HashMap;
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
    inspector: bool,
    board: bool,
    loading: bool,
    generation: u64,
    connection: u64,
    last_server_identity: Option<crate::state::ServerIdentity>,
    _poll: Task<()>,
    _state_sub: Subscription,
    _open_chat: Subscription,
}

impl GroupsView {
    fn hydrate_from_cache(&mut self, identity: Option<&crate::state::ServerIdentity>) {
        #[cfg(feature = "visual-snapshot")]
        if snapshot::current().is_some() {
            return;
        }
        let Some(raw) =
            identity.and_then(|id| crate::client::app_cache::load_social(id).groups_list)
        else {
            return;
        };
        if let Ok(list) = serde_json::from_value::<GroupList>(raw) {
            self.groups = Some(Ok(list.items));
        }
    }

    pub fn new(app_state: Entity<AppState>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (connection, initial_identity) = {
            let s = app_state.read(cx);
            (s.connection_generation, s.server_identity())
        };
        let sub = cx.observe(&app_state, |this, state, cx| {
            let (connection, next_identity, on_groups, ready) = {
                let s = state.read(cx);
                (
                    s.connection_generation,
                    s.server_identity(),
                    s.active_section == NavSection::Groups,
                    s.server_status.is_ready(),
                )
            };
            match crate::state::classify_connection_change(
                this.connection,
                connection,
                this.last_server_identity.as_ref(),
                next_identity.as_ref(),
            ) {
                crate::state::ConnectionChange::SwitchedServer => {
                    this.connection = connection;
                    this.last_server_identity = next_identity.clone();
                    this.generation = this.generation.wrapping_add(1);
                    this.groups = None;
                    this.selected = None;
                    this.feeds.clear();
                    this.inspector = false;
                    this.board = false;
                    this.loading = false;
                    this.hydrate_from_cache(next_identity.as_ref());
                }
                crate::state::ConnectionChange::ReconnectedSameServer => {
                    this.connection = connection;
                    this.generation = this.generation.wrapping_add(1);
                    this.loading = false;
                    if ready {
                        this.reload(cx);
                    }
                }
                crate::state::ConnectionChange::None => {}
            }

            for (id, feed) in &this.feeds {
                feed.update(cx, |feed, cx| {
                    feed.set_active(on_groups && this.selected.as_ref() == Some(id), cx)
                });
            }
            let should_load = ready && this.groups.is_none() && !this.loading;
            if should_load {
                this.reload(cx);
            }
            cx.notify();
        });
        let open_chat = cx.subscribe(
            &app_state,
            |this, _, event: &crate::state::OpenGroupChat, cx| {
                this.selected = Some(event.0.clone());
                this.board = false;
                cx.notify();
            },
        );
        let poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                if this
                    .update(cx, |view, cx| {
                        if view.app_state.read(cx).server_status.is_ready() && !view.loading {
                            view.reload(cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        #[allow(unused_mut)] // Only a capture changes it here.
        let mut view = Self {
            app_state,
            groups: None,
            selected: None,
            feeds: HashMap::new(),
            inspector: false,
            board: false,
            loading: false,
            generation: 0,
            connection,
            last_server_identity: initial_identity.clone(),
            _poll: poll,
            _state_sub: sub,
            _open_chat: open_chat,
        };
        #[cfg(feature = "visual-snapshot")]
        if let Some(fixture) = snapshot::current() {
            let groups = serde_json::from_value(fixture["groups"].clone());
            view.groups = Some(Ok(groups.expect("the groups of a capture")));
            view.inspector = fixture["details"].as_bool().unwrap_or_default();
            return view;
        }
        view.hydrate_from_cache(initial_identity.as_ref());
        if view.app_state.read(cx).server_status.is_ready() {
            view.reload(cx);
        }
        view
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
            async move { api.get_json("/api/groups").await },
            move |view, result, cx| {
                if view.generation != generation {
                    return;
                }
                view.loading = false;
                match result {
                    Ok(raw) => match serde_json::from_value::<GroupList>(raw.clone()) {
                        Ok(list) => {
                            if let Some(identity) = view.last_server_identity.clone() {
                                let rt = view.app_state.read(cx).runtime().clone();
                                crate::client::app_cache::update_social(
                                    &identity,
                                    rt.handle(),
                                    |cache| {
                                        cache.groups_list = Some(raw);
                                    },
                                );
                            }
                            view.groups = Some(Ok(list.items));
                        }
                        Err(e) => {
                            if !matches!(view.groups, Some(Ok(_))) {
                                view.groups = Some(Err(e.to_string()));
                            }
                        }
                    },
                    Err(e) => {
                        if !matches!(view.groups, Some(Ok(_))) {
                            view.groups = Some(Err(e.message));
                        }
                    }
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
        let rush = cx.rush_theme().on_frame();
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
                        theme::action_icon(
                            "group-new",
                            gpui_kit_assets::IconName::Plus,
                            "New group",
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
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
                        let title = g.title.clone();
                        let selected = self.selected.as_deref() == Some(id.as_str())
                            && self.app_state.read(cx).active_section == NavSection::Groups;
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
                        theme::sidebar_row(format!("group-row-{}", g.id), selected, &rush)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected = Some(id.clone());
                                this.board = false;
                                this.app_state.update(cx, |s, cx| {
                                    s.active_group_id = Some(id.clone());
                                    s.active_group_title = Some(title.clone());
                                    s.navigate(NavSection::Groups, cx);
                                });
                                cx.notify();
                            }))
                            .child(portraits)
                            .child(div().flex_1().min_w_0().truncate().child(g.title))
                    })),
            )
            .into_any_element()
    }
}
impl Render for GroupsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let active = self.app_state.read(cx).active_section == NavSection::Groups;
        // The app may restore the Groups section before the roster has arrived.
        if active && self.selected.is_none() {
            self.selected = self.list().first().map(|g| g.id.clone());
        }
        if active && let Some(selected_id) = self.selected.clone() {
            let selected_title = self
                .list()
                .iter()
                .find(|g| g.id == selected_id)
                .map(|g| g.title.clone());
            let differs = self.app_state.read(cx).active_group_id.as_deref()
                != Some(selected_id.as_str())
                || self.app_state.read(cx).active_group_title != selected_title;
            if differs {
                self.app_state.update(cx, |s, _| {
                    s.active_group_id = Some(selected_id);
                    s.active_group_title = selected_title;
                });
            }
        }
        for (id, feed) in &self.feeds {
            feed.update(cx, |feed, cx| {
                feed.set_active(active && self.selected.as_ref() == Some(id), cx)
            });
        }
        let content: AnyElement = if let Some(id) = self.selected.clone() {
            let feed = self
                .feeds
                .entry(id.clone())
                .or_insert_with(|| {
                    cx.new(|cx| {
                        #[allow(unused_mut)] // Only a capture changes it here.
                        let mut feed =
                            feed::GroupFeed::new(self.app_state.clone(), id.clone(), window, cx);
                        #[cfg(feature = "visual-snapshot")]
                        if let Some(fixture) = snapshot::current() {
                            feed.fill(fixture["chat"].clone(), cx);
                        }
                        feed
                    })
                })
                .clone();
            let group = self.list().iter().find(|g| g.id == id).cloned();
            let compact = window.viewport_size().width < px(1020.);
            let show_details = self.inspector && !self.board && group.is_some();
            feed.update(cx, |view, cx| view.set_layout(self.board, show_details, cx));
            let share = theme::side_panel_share("group-details-share", show_details, window, cx);
            let header = if self.board {
                h_flex()
                    .w_full()
                    .h(crate::shell::WINDOW_HEADER_HEIGHT)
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
                        theme::toolbar_button("group-chat-back", &rush)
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
                self.group_header(group, share, window, cx)
            } else {
                div().into_any_element()
            };
            let chat = v_flex()
                .size_full()
                .child(header)
                .child(div().flex_1().min_h_0().w_full().child(feed));
            let toggle = (!self.board && group.is_some()).then(|| {
                crate::shell::details_toggle(
                    &self.app_state,
                    "group-details-toggle",
                    show_details,
                    {
                        let groups = cx.weak_entity();
                        move |_, cx| {
                            let _ = groups.update(cx, |this, cx| {
                                this.inspector = !this.inspector;
                                cx.notify();
                            });
                        }
                    },
                )
            });
            // Beside the chat the details slide in; in a narrow window they take the whole page.
            let page = crate::shell::page_width(self.app_state.read(cx), window);
            let panel = group
                .filter(|_| share > 0.0 && (show_details || !compact))
                .and_then(|g| {
                    let details = self.group_details(g, compact, cx);
                    if compact {
                        Some(details)
                    } else {
                        theme::side_panel(share, theme::side_panel_width(page), details)
                            .map(IntoElement::into_any_element)
                    }
                });
            return h_flex()
                .relative()
                .size_full()
                .when(!compact || !show_details, |v| {
                    v.child(crate::shell::notch::work_area(
                        chat.into_any_element(),
                        rush,
                    ))
                })
                .children(panel)
                .children(toggle)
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
                            .label("Try Again")
                            .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                    )
                })
                .into_any_element()
        };
        crate::shell::notch::work_area(content, rush)
    }
}
