//! A group's persistent conversation and its linked work. The team chat of an open file is the
//! same conversation in a column beside the file.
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
        field_area, ghost_button, portrait_aura, secondary_button, section_heading,
    },
    views::chat::avatar::{bot_accent, render_bot_avatar},
    views::chat::message_row::{
        MESSAGE_GROUP_GAP, MessageAuthor, SlackMessageRow, bot_message_avatar, copy_action_button,
        message_clock_time, operator_avatar, should_group_consecutive,
    },
    views::composer::{
        Composer, ComposerEvent, ComposerMessage, Picked, attached_source_text, selected_text,
    },
};

use super::round::GroupRound;

/// Lines the group writes itself, about what no bot can say.
const GROUP_AUTHOR: &str = "system:group";
/// How often the chat rereads, while the bots are at work and otherwise.
const POLL_LIVE: Duration = Duration::from_millis(1500);
const POLL: Duration = Duration::from_secs(5);
/// The lead's portrait in a chat nobody has written in.
const PORTRAIT: f32 = 72.0;
/// The space around a file's chat column.
pub(crate) const COLUMN_INSET: gpui::Pixels = px(14.0);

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
    lead: String,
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
    #[serde(default)]
    round: Option<GroupRound>,
}

/// Why nothing can be sent now, or `None`.
type Hold = dyn Fn(&App) -> Option<SharedString>;

/// The file a chat belongs to, when it is shown beside it.
pub(crate) struct FileChat {
    pub space_id: String,
    pub path: String,
    /// What can be asked of this kind of file, shown while nobody has written.
    pub ask: SharedString,
    /// Such as edits that are not saved yet.
    pub hold: Box<Hold>,
    /// Clears what is picked in the file.
    pub drop_selection: Box<dyn Fn(&mut App)>,
}

pub struct GroupFeed {
    app_state: Entity<AppState>,
    window: gpui::AnyWindowHandle,
    /// Empty until the server has told a file its group.
    id: String,
    file: Option<FileChat>,
    /// Where a file's attachments are kept.
    conversation: String,
    round: Option<GroupRound>,
    stopping: bool,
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
        let scope = app_state.read(cx).server_identity().map(|server| {
            serde_json::to_string(&(server, "group", &id)).expect("group draft identity serializes")
        });
        let composer = composer(
            &app_state,
            ("group-composer", Composer::GROUP_PLACEHOLDER),
            scope,
            window,
            cx,
        );
        Self::build(app_state, id, None, composer, window, cx)
    }

    /// The team chat of a file. It learns its group with [`Self::join`].
    pub(crate) fn for_file(
        app_state: Entity<AppState>,
        file: FileChat,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let scope = app_state
            .read(cx)
            .file_draft_scope(&file.space_id, &file.path);
        let composer = composer(
            &app_state,
            ("file-composer", placeholder),
            scope,
            window,
            cx,
        );
        Self::build(app_state, String::new(), Some(file), composer, window, cx)
    }

    /// Fills the chat with a server answer, for captures.
    #[cfg(feature = "visual-snapshot")]
    pub fn fill(&mut self, detail: serde_json::Value, cx: &mut Context<Self>) {
        let detail = serde_json::from_value(detail).expect("a group's detail");
        self.show(detail, false, false, cx);
        cx.notify();
    }

    /// The group a file's team works in, once the server has named it.
    pub(crate) fn join(&mut self, group: &str, conversation: &str, cx: &mut Context<Self>) {
        self.conversation = conversation.to_owned();
        if self.id != group {
            self.id = group.to_owned();
            self.loaded = false;
            self.messages.clear();
            self.round = None;
            self.hydrate_from_cache(cx);
            self.reload(false, cx);
        }
    }

    /// The chat's file has a new path: what is written next goes to it there.
    pub(crate) fn file_moved(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = &mut self.file else { return };
        file.path = path.to_owned();
        let scope = self
            .app_state
            .read(cx)
            .file_draft_scope(&file.space_id, path);
        self.composer.update(cx, |composer, cx| {
            composer.set_draft_scope(scope, window, cx);
        });
    }

    pub(crate) fn members(&self) -> Vec<String> {
        self.group
            .iter()
            .flat_map(|group| group.members.iter().map(|member| member.id.clone()))
            .collect()
    }

    pub(crate) fn lead(&self) -> Option<&str> {
        self.group
            .as_ref()
            .map(|group| group.lead.as_str())
            .filter(|lead| !lead.is_empty())
    }

    /// Brings a bot into the chat, or takes it out of it.
    pub(crate) fn set_member(&mut self, bot: &str, here: bool, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let path = format!("/api/groups/{}", self.id);
        let change = json!({ (if here { "add" } else { "remove" }): [bot] });
        self.action_error = None;
        self.run(
            cx,
            async move {
                api.send_json::<serde_json::Value>(Method::PATCH, &path, Some(&change))
                    .await
            },
            |view, result, cx| {
                if let Err(err) = result {
                    view.action_error = Some(err.message);
                }
                view.reload(false, cx);
            },
        );
    }

    #[cfg(all(test, feature = "visual-snapshot"))]
    pub(crate) fn composer(&self) -> &Entity<Composer> {
        &self.composer
    }

    /// Writes a message in the chat box for the user to send.
    pub fn suggest(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.composer
            .update(cx, |composer, cx| composer.suggest(text, window, cx));
    }

    /// What the user has picked in the file; it goes with the next message.
    pub(crate) fn set_selection(&mut self, selection: Option<Picked>, cx: &mut Context<Self>) {
        self.composer
            .update(cx, |composer, cx| composer.set_selection(selection, cx));
    }

    fn build(
        app_state: Entity<AppState>,
        id: String,
        file: Option<FileChat>,
        composer: Entity<Composer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let task_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("New task title")
                .auto_grow(1, 2)
        });
        let sub = cx.subscribe(
            &composer,
            |this, _, event: &ComposerEvent, cx| match event {
                ComposerEvent::Send(message) => this.send(message.clone(), cx),
                ComposerEvent::Stop => this.stop(cx),
                ComposerEvent::DropSelection => {
                    if let Some(file) = &this.file {
                        (file.drop_selection)(cx);
                    }
                }
            },
        );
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
            file,
            conversation: String::new(),
            round: None,
            stopping: false,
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
        view.hydrate_from_cache(cx);
        view.reload(false, cx);
        view._tasks.push(cx.spawn(async move |this, cx| {
            loop {
                let Ok(wait) =
                    this.update(cx, |view, _| if view.working() { POLL_LIVE } else { POLL })
                else {
                    break;
                };
                cx.background_executor().timer(wait).await;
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

    /// The bots go on with the newest message by themselves.
    pub(crate) fn working(&self) -> bool {
        self.round.as_ref().is_some_and(GroupRound::live)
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
    fn hydrate_from_cache(&mut self, cx: &mut Context<Self>) {
        if self.id.is_empty() {
            return;
        }
        let Some(entry) = self.app_state.read(cx).server_identity().and_then(|id| {
            crate::client::app_cache::load_social(&id)
                .group_details
                .remove(&self.id)
        }) else {
            return;
        };
        if let Ok(detail) = serde_json::from_value::<Detail>(entry.value) {
            self.show(detail, false, false, cx);
        }
    }

    fn load_page(&mut self, before: Option<i64>, older: bool, cx: &mut Context<Self>) {
        if (older && self.loading_older) || (!older && self.loading) {
            return;
        }
        let Some(api) = self
            .app_state
            .read(cx)
            .api
            .clone()
            .filter(|_| !self.id.is_empty())
        else {
            return;
        };
        let earliest_page = older && before == self.messages.first().map(|m| m.seq);
        if older && before.is_none() {
            return;
        }
        let req_id = self.id.clone();
        let req_identity = self.app_state.read(cx).server_identity();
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
            async move { api.get_json(&path).await },
            move |view, result, cx| {
                if older {
                    view.loading_older = false;
                } else {
                    view.loading = false;
                }
                if view.id != req_id {
                    return;
                }
                match result {
                    Ok(raw) => match serde_json::from_value::<Detail>(raw.clone()) {
                        Ok(detail) => {
                            if !older
                                && let Some(identity) = req_identity
                                && view.app_state.read(cx).server_identity().as_ref()
                                    == Some(&identity)
                            {
                                let rt = view.app_state.read(cx).runtime().clone();
                                let group_id = req_id.clone();
                                crate::client::app_cache::update_social(
                                    &identity,
                                    rt.handle(),
                                    |cache| {
                                        cache.put_group_detail(&group_id, raw);
                                    },
                                );
                            }
                            view.show(detail, older, earliest_page, cx);
                        }
                        Err(err) => {
                            if !view.loaded || older {
                                view.error = Some(err.to_string());
                            }
                        }
                    },
                    Err(err) => {
                        if !view.loaded || older {
                            view.error = Some(err.message);
                        }
                    }
                }
            },
        );
    }
    /// Puts one page of the chat on screen: the newest messages, or older ones above them.
    fn show(&mut self, detail: Detail, older: bool, earliest_page: bool, cx: &mut Context<Self>) {
        self.error = None;
        if earliest_page || !self.loaded {
            self.has_more = detail.has_more;
        }
        let follow = !self.loaded || (!older && self.at_bottom());
        let offset = self.scroll.offset();
        let max_offset = self.scroll.max_offset();
        let preserve_scroll = earliest_page && !self.board;
        self.loaded = true;
        if !older {
            let members = detail.group.members.iter().map(|m| m.id.clone()).collect();
            self.group = Some(detail.group);
            self.tasks = detail.tasks;
            self.round = detail.round;
            self.stopping &= self.working();
            let (working, label) = (self.working(), self.working_label(cx));
            self.composer.update(cx, |composer, cx| {
                composer.set_group_members(members, cx);
                composer.set_working(working, label, cx);
            });
        }
        for message in detail.messages {
            if let Some(existing) = self.messages.iter_mut().find(|m| m.id == message.id) {
                *existing = message;
            } else {
                self.messages.push(message);
            }
        }
        self.messages.sort_by_key(|m| m.seq);
        if follow {
            self.scroll.scroll_to_bottom();
        } else if preserve_scroll {
            let scroll = self.scroll.clone();
            let entity = cx.entity_id();
            let _ = self.window.update(cx, |_, window, _| {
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

    /// Tells the chat box whether its held message reached the server. Deferred, since a send can
    /// fail while the window is still handling the chat box's event.
    fn finish_send(&self, request_id: String, ok: bool, cx: &mut Context<Self>) {
        let composer = self.composer.clone();
        let window = self.window;
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                composer.update(cx, |composer, cx| {
                    composer.finish_send_for(&request_id, ok, window, cx)
                });
            });
        });
    }

    fn send(&mut self, message: ComposerMessage, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        let held = self.file.as_ref().and_then(|file| (file.hold)(cx));
        let refusal = if let Some(reason) = held {
            Some(reason.to_string())
        } else if self.app_state.read(cx).api.is_none() {
            Some("Server is not connected".into())
        } else if self.id.is_empty() {
            Some("The chat is still loading. Try again.".into())
        } else {
            None
        };
        if refusal.is_some() {
            self.action_error = refusal;
            self.finish_send(message.request_id, false, cx);
            cx.notify();
            return;
        }
        if self.file.is_some() && !message.attachments.is_empty() {
            self.stage(message, cx);
            return;
        }
        let Some(api) = self.app_state.read(cx).api.clone() else {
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
        let text = selected_text(&message.text, self.composer.read(cx).selection());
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
                view.finish_send(composer_id, ok, cx);
            },
        );
    }

    /// A file's attachments are kept on this computer until the server has them all, so a large
    /// one survives a lost connection or a restart.
    fn stage(&mut self, mut message: ComposerMessage, cx: &mut Context<Self>) {
        let Some(file) = &self.file else { return };
        message.text = selected_text(&message.text, self.composer.read(cx).selection());
        let target = crate::client::source_drafts::DraftTarget::Space {
            space_id: file.space_id.clone(),
            path: file.path.clone(),
            conversation: self.conversation.clone(),
            parent: self.reply.clone(),
        };
        self.action_error = None;
        let request_id = message.request_id.clone();
        let feed = cx.entity().downgrade();
        self.app_state.update(cx, |state, cx| {
            state.stage_attachment_draft(
                message,
                target,
                move |_, ok, cx| {
                    // This chat can still be the one staging.
                    cx.defer(move |cx| {
                        let _ = feed.update(cx, |feed, cx| {
                            if ok {
                                feed.reply = None;
                            }
                            feed.finish_send(request_id, ok, cx);
                            feed.reload(false, cx);
                        });
                    });
                },
                cx,
            );
        });
    }

    /// Ends the turns of every bot in this chat.
    fn stop(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.stopping || self.id.is_empty() {
            return;
        }
        self.stopping = true;
        self.action_error = None;
        let path = format!("/api/groups/{}/stop", self.id);
        self.run(
            cx,
            async move { api.post_json::<serde_json::Value>(&path, None).await },
            |view, result, cx| {
                if let Err(err) = result {
                    view.stopping = false;
                    view.action_error = Some(err.message);
                }
                view.reload(false, cx);
            },
        );
    }
}

fn composer(
    app_state: &Entity<AppState>,
    (id, placeholder): (&'static str, &'static str),
    draft: Option<String>,
    window: &mut Window,
    cx: &mut Context<GroupFeed>,
) -> Entity<Composer> {
    cx.new(|cx| {
        let mut composer =
            Composer::new(app_state.clone(), id, placeholder, window, cx).hold_until_sent();
        composer.set_draft_scope(draft, window, cx);
        composer
    })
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
    /// Who is at work, for the chat box's Stop.
    fn working_label(&self, cx: &App) -> Option<String> {
        let round = self.round.as_ref().filter(|round| round.live())?;
        let mut bots: Vec<_> = round.working.iter().map(|turn| &turn.bot_id).collect();
        bots.sort();
        bots.dedup();
        Some(match bots.as_slice() {
            [] => "Reading your message".into(),
            [bot] => format!("{} is working", self.name(bot, cx)),
            more => format!("{} bots are working", more.len()),
        })
    }

    /// A chat nobody has written in: who leads it and what can be asked.
    fn render_quiet(&self, rush: RushTheme, cx: &App) -> AnyElement {
        let agents = &self.app_state.read(cx).agents;
        let lead = self.lead().unwrap_or("main");
        let agent = agents.iter().find(|agent| agent.matches_id(lead));
        let name = agent.map_or_else(|| self.name(lead, cx), |agent| agent.name.clone());
        let ask = self.file.as_ref().map_or_else(
            || "Say what you need. The group lead answers, or name any teammate with @.".into(),
            |file| file.ask.clone(),
        );
        v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_4()
            .child(portrait_aura(
                render_bot_avatar(agent, lead, PORTRAIT, cx),
                px(PORTRAIT),
                bot_accent(agent, lead, rush.is_dark).fill,
                &rush,
            ))
            .child(
                v_flex()
                    .max_w(px(280.0))
                    .gap_1()
                    .text_center()
                    .child(section_heading(div()).text_color(rush.text).child(name))
                    .child(
                        div()
                            .type_size(TYPE_SECONDARY)
                            .text_color(rush.text_muted)
                            .child(ask),
                    ),
            )
            .into_any_element()
    }

    /// A line from the group itself.
    fn note_row(&self, message: &Message, rush: RushTheme) -> AnyElement {
        div()
            .id(SharedString::from(format!("group-note-{}", message.id)))
            .w_full()
            .py_2()
            .text_center()
            .type_size(TYPE_MICRO)
            .text_color(rush.text_muted)
            .child(message.body.clone())
            .into_any_element()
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
        let body_el = crate::views::chat::group_bubble(&msg_id, &m.body, is_user, on_send, rush);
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
                    .child(div().flex_1().child(field_area(&self.task_input, &rush)))
                    .child(
                        secondary_button("group-add-task")
                            .label("Add Task")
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
        let padding = if self.file.is_some() {
            COLUMN_INSET
        } else {
            crate::theme::page_content_padding(window)
        };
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
                            "Load Missing Messages"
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
            if message.author == GROUP_AUTHOR {
                rows.push(self.note_row(message, rush));
                prev_author = None;
                prev_created_at = None;
                continue;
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
            let starts_group = !compact && index > 0 && !show_day && !has_seq_gap;
            rows.push(if starts_group {
                div()
                    .w_full()
                    .pt(MESSAGE_GROUP_GAP)
                    .child(row)
                    .into_any_element()
            } else {
                row
            });
            prev_author = Some(message.author.as_str());
            prev_created_at = Some(&message.created_at);
        }
        // Bots at work show once.
        let agents = &self.app_state.read(cx).agents;
        if let Some(round) = &self.round {
            use crate::views::chat::presence::{BotPresence, render_presence_row};
            for turn in round.speaking() {
                let bot = agents.iter().find(|a| a.matches_id(&turn.bot_id));
                let presence = if turn.state == "processing" {
                    BotPresence::Working
                } else {
                    BotPresence::Thinking
                };
                rows.push(render_presence_row(
                    format!("group-presence-{}-{}", self.id, turn.bot_id),
                    bot,
                    &turn.bot_id,
                    presence,
                    bot.and_then(|a| a.current_step.as_deref()),
                    Default::default(),
                    cx,
                ));
            }
        }
        let quiet = self.messages.is_empty() && (self.loaded || self.file.is_some());
        let quiet = (quiet && !self.working()).then(|| self.render_quiet(rush, cx));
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
                        .px(padding)
                        .gap_2()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.danger)
                        .child(format!("Could not refresh the chat: {error}"))
                        .child(
                            ghost_button("group-retry")
                                .label("Try Again")
                                .on_click(cx.listener(|this, _, _, cx| this.reload(false, cx))),
                        ),
                )
            })
            .when_some(self.action_error.clone(), |v, error| {
                v.child(
                    div()
                        .px(padding)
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
                                                "Load Earlier Messages"
                                            })
                                            .disabled(self.loading_older)
                                            .on_click(
                                                cx.listener(|this, _, _, cx| this.reload(true, cx)),
                                            ),
                                    )
                                })
                                .when(
                                    quiet.is_none() && !self.loaded && self.error.is_none(),
                                    |v| {
                                        v.child(
                                            div()
                                                .text_color(rush.text_muted)
                                                .child("Loading conversation…"),
                                        )
                                    },
                                )
                                .children(quiet)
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
                                        crate::theme::cancel_button("group-cancel-reply").on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.reply = None;
                                                cx.notify();
                                            }),
                                        ),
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
