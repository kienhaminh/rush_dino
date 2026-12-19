//! A group's persistent conversation and its linked work.
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, ExternalPaths, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled, Subscription, Task, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable, Icon, h_flex,
    input::{InputEvent, TextareaState},
    v_flex,
};
use reqwest::Method;
use serde::Deserialize;
use serde_json::json;

use crate::{
    client::ApiError,
    state::AppState,
    theme::{
        ActiveRushTheme as _, RADIUS_LG, RushTheme, TYPE_MICRO, TYPE_SECONDARY, TypeScale as _,
        field_area, ghost_button, secondary_button,
    },
    views::chat::message_row::{
        MessageAuthor, SlackMessageRow, bot_message_avatar, copy_action_button, message_clock_time,
        message_divider, operator_avatar, should_group_consecutive,
    },
    views::composer::{Composer, ComposerEvent, ComposerMessage, attached_source_text},
};

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Member {
    id: String,
    display_name: String,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Group {
    #[serde(default)]
    members: Vec<Member>,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Delivery {
    bot_id: String,
    state: String,
    error: Option<String>,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Message {
    id: String,
    seq: i64,
    author: String,
    body: String,
    parent_id: Option<String>,
    created_at: String,
    #[serde(default)]
    silent: bool,
    #[serde(default)]
    deliveries: Vec<Delivery>,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Work {
    id: String,
    title: String,
    status: String,
    #[serde(default)]
    archived_at: Option<String>,
    assigned_agent: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Detail {
    group: Group,
    messages: Vec<Message>,
    has_more: bool,
    tasks: Vec<Work>,
}

pub struct GroupFeed {
    app_state: Entity<AppState>,
    window: gpui::AnyWindowHandle,
    id: String,
    group: Option<Group>,
    messages: Vec<Message>,
    tasks: Vec<Work>,
    active: bool,
    loaded: bool,
    loading: bool,
    loading_older: bool,
    has_more: bool,
    error: Option<String>,
    action_error: Option<String>,
    composer: Entity<Composer>,
    uploaded: Option<(String, Vec<String>)>,
    task_input: Entity<TextareaState>,
    task_draft: String,
    reply: Option<String>,
    sending: bool,
    creating_task: bool,
    board: bool,
    details_open: bool,
    scroll: ScrollHandle,
    drag_over: bool,
    drag_icon: gpui_kit_assets::IconName,
    drag_label: String,
    _tasks: Vec<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl GroupFeed {
    pub fn new(
        app_state: Entity<AppState>,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let composer = cx.new(|cx| {
            let mut composer = Composer::new(
                app_state.clone(),
                "group-composer",
                Composer::GROUP_PLACEHOLDER,
                window,
                cx,
            )
            .hold_until_sent();
            let scope = app_state.read(cx).server_identity().map(|server| {
                serde_json::to_string(&(server, "group", &id))
                    .expect("group draft identity serializes")
            });
            composer.set_draft_scope(scope, window, cx);
            composer
        });
        let task_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("New task title")
                .auto_grow(1, 2)
        });
        let sub = cx.subscribe(&composer, |this, _, event: &ComposerEvent, cx| {
            if let ComposerEvent::Send(message) = event {
                this.send(message.clone(), cx);
            }
        });
        let task_sub = cx.subscribe(&task_input, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.task_draft = input.read(cx).value().to_string();
                cx.notify();
            }
        });
        let mut view = Self {
            app_state,
            window: window.window_handle(),
            id,
            group: None,
            messages: Vec::new(),
            tasks: Vec::new(),
            active: true,
            loaded: false,
            loading: false,
            loading_older: false,
            has_more: false,
            error: None,
            action_error: None,
            composer,
            uploaded: None,
            task_input,
            task_draft: String::new(),
            reply: None,
            sending: false,
            creating_task: false,
            board: false,
            details_open: false,
            scroll: ScrollHandle::new(),
            drag_over: false,
            drag_icon: gpui_kit_assets::IconName::Upload,
            drag_label: String::new(),
            _tasks: Vec::new(),
            _subscriptions: vec![sub, task_sub],
        };
        view.reload(false, cx);
        view._tasks.push(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                if this
                    .update(cx, |view, cx| {
                        if view.active && !view.loading {
                            view.reload(false, cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
        view
    }
    fn at_bottom(&self) -> bool {
        self.scroll.offset().y + self.scroll.max_offset().y <= px(20.)
    }

    pub fn set_layout(&mut self, board: bool, details_open: bool, cx: &mut Context<Self>) {
        if self.board != board || self.details_open != details_open {
            if !board && self.at_bottom() {
                self.scroll.scroll_to_bottom();
            }
            self.board = board;
            self.details_open = details_open;
            cx.notify();
        }
    }
    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active != active {
            self.active = active;
            if active {
                self.reload(false, cx);
            }
        }
    }
    fn run<T: Send + 'static>(
        &self,
        cx: &mut Context<Self>,
        fut: impl std::future::Future<Output = Result<T, ApiError>> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<T, ApiError>, &mut Context<Self>) + 'static,
    ) {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.app_state.read(cx).runtime().spawn(async move {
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
    fn reload(&mut self, older: bool, cx: &mut Context<Self>) {
        let before = if older {
            self.messages.first().map(|m| m.seq)
        } else {
            None
        };
        self.load_page(before, older, cx);
    }
    fn load_page(&mut self, before: Option<i64>, older: bool, cx: &mut Context<Self>) {
        if (older && self.loading_older) || (!older && self.loading) {
            return;
        }
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let earliest_page = older && before == self.messages.first().map(|m| m.seq);
        if older && before.is_none() {
            return;
        }
        if older {
            self.loading_older = true;
        } else {
            self.loading = true;
        }
        let path = match before {
            Some(seq) => format!("/api/groups/{}?before={seq}&limit=80", self.id),
            None => format!("/api/groups/{}?limit=80", self.id),
        };
        self.run(
            cx,
            async move { api.get::<Detail>(&path).await },
            move |view, result, cx| {
                if older {
                    view.loading_older = false;
                } else {
                    view.loading = false;
                }
                match result {
                    Ok(detail) => {
                        view.error = None;
                        if earliest_page || !view.loaded {
                            view.has_more = detail.has_more;
                        }
                        let follow = !view.loaded || (!older && view.at_bottom());
                        let offset = view.scroll.offset();
                        let max_offset = view.scroll.max_offset();
                        let preserve_scroll = earliest_page && !view.board;
                        view.loaded = true;
                        if !older {
                            let members =
                                detail.group.members.iter().map(|m| m.id.clone()).collect();
                            view.composer.update(cx, |composer, cx| {
                                composer.set_group_members(members, cx);
                            });
                            view.group = Some(detail.group);
                            view.tasks = detail.tasks;
                        }
                        for message in detail.messages {
                            if let Some(existing) =
                                view.messages.iter_mut().find(|m| m.id == message.id)
                            {
                                *existing = message;
                            } else {
                                view.messages.push(message);
                            }
                        }
                        view.messages.sort_by_key(|m| m.seq);
                        if follow {
                            view.scroll.scroll_to_bottom();
                        } else if preserve_scroll {
                            let scroll = view.scroll.clone();
                            let entity = cx.entity_id();
                            let _ = view.window.update(cx, |_, window, _| {
                                // Wait until the updated transcript has been laid out.
                                window.on_next_frame(move |window, _| {
                                    window.on_next_frame(move |_, cx| {
                                        if scroll.offset() == offset {
                                            let mut next = offset;
                                            next.y -= scroll.max_offset().y - max_offset.y;
                                            scroll.set_offset(next);
                                            cx.notify(entity);
                                        }
                                    });
                                });
                            });
                        }
                    }
                    Err(err) => view.error = Some(err.message),
                }
            },
        );
    }
    fn send(&mut self, message: ComposerMessage, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        let Some(api) = self.app_state.read(cx).api.clone() else {
            self.action_error = Some("Server is not connected".into());
            let id = message.request_id.clone();
            let input = self.composer.clone();
            let _ = self.window.update(cx, |_, window, cx| {
                input.update(cx, |input, cx| {
                    input.finish_send_for(&id, false, window, cx)
                })
            });
            return;
        };
        let composer_id = message.request_id.clone();
        let request_id = format!("{}:0:{}", composer_id, self.reply.as_deref().unwrap_or(""));
        let cached = self
            .uploaded
            .as_ref()
            .filter(|(id, _)| id == &composer_id)
            .map(|(_, paths)| paths.clone());
        let paths = message.attachment_paths();
        let text = message.text;
        let sent_reply = self.reply.clone();
        let parent = sent_reply.clone();

        let path = format!("/api/groups/{}/messages", self.id);
        self.sending = true;
        self.action_error = None;
        self.run(
            cx,
            async move {
                let uploaded = match cached {
                    Some(paths) => paths,
                    None if paths.is_empty() => Vec::new(),
                    None => api.upload_chat_attachments(paths).await?,
                };
                let body = attached_source_text(&text, &uploaded);
                let payload = json!({
                    "body": body,
                    "parentId": parent,
                    "silent": false,
                    "requestId": request_id,
                });
                let result = api
                    .send_json::<Message>(Method::POST, &path, Some(&payload))
                    .await;
                Ok((uploaded, result))
            },
            move |view, result, cx| {
                view.sending = false;
                let result = result.and_then(|(uploaded, result)| {
                    if result.is_err() {
                        view.uploaded = Some((composer_id.clone(), uploaded));
                    }
                    result
                });
                let ok = result.is_ok();
                match result {
                    Ok(message) => {
                        if !view.messages.iter().any(|m| m.id == message.id) {
                            view.messages.push(message);
                            view.messages.sort_by_key(|m| m.seq);
                        }
                        if view.reply == sent_reply {
                            view.reply = None;
                        }
                        view.scroll.scroll_to_bottom();
                        view.uploaded = None;
                        view.reload(false, cx);
                    }
                    Err(err) => view.action_error = Some(err.message),
                }
                let input = view.composer.clone();
                let _ = view.window.update(cx, |_, window, cx| {
                    input.update(cx, |input, cx| {
                        input.finish_send_for(&composer_id, ok, window, cx)
                    })
                });
            },
        );
    }
}

impl GroupFeed {
    fn create_task(&mut self, cx: &mut Context<Self>) {
        let title = self.task_draft.trim().to_owned();
        if title.is_empty() || self.creating_task {
            return;
        }
        let Some(api) = self.app_state.read(cx).api.clone() else {
            self.action_error = Some("Server is not connected".into());
            return;
        };
        let sent = self.task_draft.clone();
        let path = format!("/api/groups/{}/tasks", self.id);
        self.creating_task = true;
        self.action_error = None;
        self.run(
            cx,
            async move {
                api.send_json::<Work>(Method::POST, &path, Some(&json!({"title": title})))
                    .await
            },
            move |view, result, cx| {
                view.creating_task = false;
                match result {
                    Ok(task) => {
                        if !view.tasks.iter().any(|t| t.id == task.id) {
                            view.tasks.push(task);
                        }
                        if view.task_draft == sent {
                            view.task_draft.clear();
                            let input = view.task_input.clone();
                            let _ = view.window.update(cx, |_, window, cx| {
                                input.update(cx, |input, cx| input.set_value("", window, cx))
                            });
                        }
                        view.reload(false, cx);
                    }
                    Err(err) => view.action_error = Some(err.message),
                }
            },
        );
    }
    fn name(&self, id: &str, cx: &App) -> String {
        if id == "operator" {
            return "You".into();
        }
        self.group
            .as_ref()
            .and_then(|g| g.members.iter().find(|m| m.id == id))
            .map(|m| m.display_name.clone())
            .or_else(|| {
                self.app_state
                    .read(cx)
                    .agents
                    .iter()
                    .find(|a| a.matches_id(id))
                    .map(|a| a.name.trim())
                    .filter(|n| !n.is_empty())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| crate::models::fallback_bot_label(id).to_owned())
    }
    fn message_row(
        &self,
        index: usize,
        compact: bool,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let m = &self.messages[index];
        let is_user = m.author == "operator";
        let reply_id = m.id.clone();
        // Consecutive bot replies already have their context immediately above them.
        let parent = m
            .parent_id
            .as_deref()
            .filter(|id| is_user || index == 0 || self.messages[index - 1].id != *id)
            .map(|id| {
                let Some(original) = self.messages.iter().find(|p| p.id == id) else {
                    return ("an earlier message".to_owned(), None);
                };
                let author = if original.author == "operator" {
                    "you".to_owned()
                } else {
                    self.name(&original.author, cx)
                };
                let preview: String = original.body.chars().take(240).collect();
                (author, Some(preview))
            });
        let failed = m.deliveries.iter().find(|d| d.state == "failed");
        let agent = self
            .app_state
            .read(cx)
            .agents
            .iter()
            .find(|a| a.matches_id(&m.author))
            .cloned();
        let author = m.author.clone();
        let msg_id = m.id.clone();
        let reply_error = failed.map(|d| {
            format!(
                "{} could not receive this{}",
                self.name(&d.bot_id, cx),
                d.error
                    .as_ref()
                    .map(|e| format!(": {e}"))
                    .unwrap_or_default()
            )
        });
        let author_name: SharedString = if is_user {
            "You".into()
        } else {
            self.name(&author, cx).into()
        };
        let author_tombstone =
            !is_user && agent.is_none() && uuid::Uuid::parse_str(&author).is_ok();
        let author_avatar = if is_user {
            operator_avatar(rush, cx)
        } else {
            bot_message_avatar(agent.as_ref(), &author, cx)
        };
        let feed = cx.entity().downgrade();
        let on_send: crate::native_ui::renderer::ActionHandler =
            std::rc::Rc::new(move |text, _, cx| {
                let message = ComposerMessage {
                    text,
                    attachments: Vec::new(),
                    request_id: uuid::Uuid::new_v4().to_string(),
                    draft: None,
                };
                let _ = feed.update(cx, |feed, cx| feed.send(message, cx));
            });
        let body_el = crate::views::chat::group_bubble(&msg_id, &m.body, is_user, on_send, cx);
        let copy_text = if is_user {
            let plain = crate::models::spaces::tags_as_text(&m.body);
            crate::views::chat::parse_operator_message(&plain).text
        } else {
            m.body.clone()
        };
        let mut actions = vec![
            crate::theme::icon_button_xs(SharedString::from(format!("reply-{msg_id}")))
                .icon(gpui_kit_assets::IconName::Reply)
                .tooltip("Reply")
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.reply = Some(reply_id.clone());
                    let focus = this.composer.read(cx).focus_handle(cx);
                    window.focus(&focus, cx);
                    cx.notify();
                }))
                .into_any_element(),
        ];
        if !copy_text.trim().is_empty() {
            actions.push(copy_action_button(
                SharedString::from(format!("group-copy-{msg_id}")),
                copy_text,
            ));
        }
        let meta_line = parent.map(|(parent_author, preview)| {
            let verb = if is_user { "Reply to" } else { "replied to" };
            h_flex()
                .id(SharedString::from(format!("group-parent-{msg_id}")))
                .min_w_0()
                .type_size(TYPE_MICRO)
                .text_color(rush.text_muted)
                .when_some(preview, |v, text| {
                    v.tooltip(move |window, cx| {
                        gpui_component::tooltip::Tooltip::new(text.clone()).build(window, cx)
                    })
                })
                .child(div().truncate().child(format!("{verb} {parent_author}")))
                .into_any_element()
        });
        let footer = reply_error.map(|err_text| {
            div()
                .type_size(TYPE_MICRO)
                .text_color(rush.danger)
                .child(err_text)
                .into_any_element()
        });

        SlackMessageRow::new(
            SharedString::from(format!("group-message-{msg_id}")),
            MessageAuthor {
                avatar: author_avatar,
                name: author_name,
                name_muted: author_tombstone,
                badge: m.silent.then(|| SharedString::from("Note")),
            },
            body_el,
            rush,
        )
        .compact(compact)
        .timestamp(message_clock_time(Some(&m.created_at)).map(SharedString::from))
        .meta_line(meta_line)
        .footer(footer)
        .actions(actions)
        .into_any_element()
    }
    fn render_board(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let stages: std::collections::HashMap<_, _> = self
            .app_state
            .read(cx)
            .bot_tasks
            .iter()
            .map(|task| (task.id.as_str(), task.board_stage()))
            .collect();
        let columns = crate::models::board::BOARD_COLUMNS
            .iter()
            .map(|column| {
                let rows =
                    self.tasks
                        .iter()
                        .filter(|t| {
                            let stage = stages.get(t.id.as_str()).copied().unwrap_or(
                                match t.status.as_str() {
                                    "review" | "blocked" => "in_progress",
                                    "backlog" => "todo",
                                    "done" => "completed",
                                    other => other,
                                },
                            );
                            t.archived_at.is_none() && column.matches(stage)
                        })
                        .map(|task| {
                            v_flex()
                                .p_3()
                                .gap_1()
                                .rounded(RADIUS_LG)
                                .bg(rush.item)
                                .child(
                                    div()
                                        .type_size(TYPE_SECONDARY)
                                        .text_color(rush.text)
                                        .child(task.title.clone()),
                                )
                                .when_some(task.assigned_agent.as_ref(), |v, id| {
                                    v.child(
                                        div()
                                            .type_size(TYPE_MICRO)
                                            .text_color(rush.text_muted)
                                            .child(self.name(id, cx)),
                                    )
                                })
                                .into_any_element()
                        })
                        .collect::<Vec<_>>();
                v_flex()
                    .flex_1()
                    .min_w(px(180.0))
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(crate::views::board::board_dot(column.tone, rush))
                            .child(
                                div()
                                    .type_size(TYPE_SECONDARY)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rush.text)
                                    .child(format!("{}  {}", column.label, rows.len())),
                            ),
                    )
                    .children(rows)
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        v_flex()
            .size_full()
            .gap_3()
            .p_4()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().child(field_area(&self.task_input)))
                    .child(
                        secondary_button("group-add-task")
                            .label("Add task")
                            .disabled(self.creating_task || self.task_draft.trim().is_empty())
                            .on_click(cx.listener(|this, _, _, cx| this.create_task(cx))),
                    ),
            )
            .child(
                div()
                    .id("group-board-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_x_scroll()
                    .overflow_y_scroll()
                    .child(
                        v_flex()
                            .gap_4()
                            .child(h_flex().w_full().items_start().gap_3().children(columns)),
                    ),
            )
            .into_any_element()
    }
}

impl Render for GroupFeed {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let padding = crate::theme::page_content_padding(window);
        let mut rows = Vec::new();
        let today = chrono::Local::now().date_naive();
        let mut previous_day = None;
        let mut prev_author: Option<&str> = None;
        let mut prev_created_at: Option<&str> = None;
        for (index, message) in self.messages.iter().enumerate() {
            let mut has_seq_gap = false;
            if index > 0 && message.seq > self.messages[index - 1].seq + 1 {
                has_seq_gap = true;
                prev_author = None;
                prev_created_at = None;
                let before = message.seq;
                rows.push(
                    ghost_button(SharedString::from(format!("group-gap-{before}")))
                        .label(if self.loading_older {
                            "Loading…"
                        } else {
                            "Load missing messages"
                        })
                        .disabled(self.loading_older)
                        .on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.load_page(Some(before), true, cx)
                            }),
                        )
                        .into_any_element(),
                );
            }
            let day =
                crate::views::chat::format_day_label_with_today(Some(&message.created_at), today);
            let show_day = day != previous_day;
            if show_day {
                if let Some(label) = day.as_ref() {
                    rows.push(crate::views::chat::render_day_divider(
                        label.clone().into(),
                        rush,
                    ));
                }
                previous_day = day;
                prev_author = None;
                prev_created_at = None;
            }
            let is_user = message.author == "operator";
            let has_visible_parent = message
                .parent_id
                .as_deref()
                .is_some_and(|id| is_user || index == 0 || self.messages[index - 1].id != id);
            let compact = index > 0
                && !has_seq_gap
                && !show_day
                && !message.silent
                && !has_visible_parent
                && should_group_consecutive(
                    prev_author == Some(message.author.as_str()),
                    prev_created_at,
                    Some(&message.created_at),
                );
            let row = self.message_row(index, compact, rush, cx);
            if !compact && index > 0 && !show_day && !has_seq_gap {
                rows.push(
                    div()
                        .w_full()
                        .py(px(3.0))
                        .child(message_divider(rush))
                        .into_any_element(),
                );
            }
            rows.push(row);
            prev_author = Some(message.author.as_str());
            prev_created_at = Some(&message.created_at);
        }
        // A member can have several queued messages. Show one presence row per bot,
        // and keep work from its other conversations out of this transcript.
        let agents = &self.app_state.read(cx).agents;
        let mut working = std::collections::HashSet::new();
        for delivery in self.messages.iter().flat_map(|m| &m.deliveries) {
            use crate::views::chat::presence::{BotPresence, render_presence_row};
            if matches!(delivery.state.as_str(), "pending" | "processing")
                && working.insert(&delivery.bot_id)
            {
                let bot = agents.iter().find(|a| a.matches_id(&delivery.bot_id));
                rows.push(render_presence_row(
                    format!("group-presence-{}-{}", self.id, delivery.bot_id),
                    bot,
                    &delivery.bot_id,
                    BotPresence::Working,
                    bot.and_then(|a| a.current_step.as_deref()),
                    Default::default(),
                    cx,
                ));
            }
        }
        let reply_label = self.reply.as_ref().map(|id| {
            self.messages
                .iter()
                .find(|m| &m.id == id)
                .map(|m| format!("Replying to {}", self.name(&m.author, cx)))
                .unwrap_or_else(|| "Replying to a message".into())
        });
        if self.drag_over && !cx.has_active_drag() {
            self.drag_over = false;
            self.drag_icon = gpui_kit_assets::IconName::Upload;
            self.drag_label.clear();
        }
        let show_drop_overlay = !self.board && self.drag_over && cx.has_active_drag();
        let drop_icon = self.drag_icon;
        let drop_label = self.drag_label.clone();
        v_flex()
            .id("group-feed-pane")
            .relative()
            .size_full()
            .min_h_0()
            .bg(rush.surface)
            .when(!self.board, |pane| {
                pane.on_drag_move::<ExternalPaths>(cx.listener(
                    |this, event: &gpui::DragMoveEvent<ExternalPaths>, _, cx| {
                        let over = event.bounds.contains(&event.event.position);
                        let (icon, label) =
                            crate::views::composer::drop_overlay_copy(event.drag(cx).paths());
                        if over != this.drag_over
                            || icon != this.drag_icon
                            || label != this.drag_label
                        {
                            this.drag_over = over;
                            this.drag_icon = icon;
                            this.drag_label = label;
                            cx.notify();
                        }
                    },
                ))
                .on_file_drop_exit(cx.listener(|this, _, _, cx| {
                    if this.drag_over {
                        this.drag_over = false;
                        this.drag_icon = gpui_kit_assets::IconName::Upload;
                        this.drag_label.clear();
                        cx.notify();
                    }
                }))
                .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                    this.drag_over = false;
                    this.drag_icon = gpui_kit_assets::IconName::Upload;
                    this.drag_label.clear();
                    let items: Vec<_> = paths.paths().to_vec();
                    this.composer.update(cx, |composer, cx| {
                        composer.add_attachments(items, cx);
                    });
                    cx.notify();
                }))
            })
            .when_some(self.error.clone(), |v, error| {
                v.child(
                    h_flex()
                        .px_4()
                        .gap_2()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.danger)
                        .child(format!("Could not refresh group: {error}"))
                        .child(
                            ghost_button("group-retry")
                                .label("Try again")
                                .on_click(cx.listener(|this, _, _, cx| this.reload(false, cx))),
                        ),
                )
            })
            .when_some(self.action_error.clone(), |v, error| {
                v.child(
                    div()
                        .px_4()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.danger)
                        .child(error),
                )
            })
            .when(self.board, |v| v.child(self.render_board(rush, cx)))
            .when(!self.board, |v| {
                v.child(
                    div()
                        .id("group-transcript")
                        .w_full()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .child(
                            v_flex()
                                .w_full()
                                .min_h_full()
                                .justify_end()
                                .p(padding)
                                .gap(px(2.0))
                                .when(self.has_more, |v| {
                                    v.child(
                                        ghost_button("group-earlier")
                                            .label(if self.loading_older {
                                                "Loading…"
                                            } else {
                                                "Load earlier messages"
                                            })
                                            .disabled(self.loading_older)
                                            .on_click(
                                                cx.listener(|this, _, _, cx| this.reload(true, cx)),
                                            ),
                                    )
                                })
                                .when(!self.loaded && self.error.is_none(), |v| {
                                    v.child(
                                        div()
                                            .text_color(rush.text_muted)
                                            .child("Loading conversation…"),
                                    )
                                })
                                .when(self.loaded && self.messages.is_empty(), |v| {
                                    v.child(
                                        div()
                                            .text_color(rush.text_muted)
                                            .child("Start the conversation. Mention a bot or reply to address someone; other messages invite up to four relevant bots."),
                                    )
                                })
                                .children(rows),
                        ),
                )
                .child(
                    v_flex()
                        .w_full()
                        .px(padding)
                        .pb(padding)
                        .gap_2()
                        .when_some(reply_label, |v, label| {
                            v.child(
                                h_flex()
                                    .gap_2()
                                    .type_size(TYPE_MICRO)
                                    .text_color(rush.text_muted)
                                    .min_w_0()
                                    .child(div().flex_1().min_w_0().truncate().child(label))
                                    .child(
                                        ghost_button("group-cancel-reply")
                                            .label("Cancel")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.reply = None;
                                                cx.notify();
                                            })),
                                    ),
                            )
                        })
                        .flex_shrink_0()
                        .child(self.composer.clone()),
                )
            })
            .when(show_drop_overlay, |pane| {
                pane.child(
                    h_flex()
                        .absolute()
                        .inset_3()
                        .rounded(RADIUS_LG)
                        .border_1()
                        .border_color(rush.accent)
                        .bg(rush.accent_surface.opacity(0.92))
                        .gap_2()
                        .items_center()
                        .justify_center()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.accent_text)
                        .child(Icon::new(drop_icon).size(crate::theme::ICON_LG))
                        .child(drop_label),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::Detail;

    #[test]
    fn detail_accepts_server_messages_and_linked_tasks() {
        let detail: Detail = serde_json::from_value(serde_json::json!({
            "group": {"title":"Launch", "lead":"lead", "spaceId":"space", "members":[{"id":"lead", "slug":"dino", "displayName":"Dino"}]},
            "messages": [{"id":"m1", "seq":1, "author":"operator", "body":"@dino hello", "parentId":null, "createdAt":"2026-12-14T00:00:00Z", "deliveries":[{"botId":"lead", "state":"failed", "error":"offline"}]}],
            "hasMore":true,
            "tasks":[{"id":"t1", "title":"Ship", "status":"in_progress", "assignedAgent":"lead"}]
        })).unwrap();
        assert_eq!(detail.group.members[0].id, "lead");
        assert_eq!(
            detail.messages[0].deliveries[0].error.as_deref(),
            Some("offline")
        );
        assert_eq!(detail.tasks[0].assigned_agent.as_deref(), Some("lead"));
        assert!(detail.has_more);
    }
}
