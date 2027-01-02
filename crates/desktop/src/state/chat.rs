use std::sync::Arc;

use gpui::Context;

use super::app::AppState;
use super::feed::chat_message_to_direct;
use super::types::{OptimisticDirectMessage, OptimisticMessage, ServerStatus};
use crate::models::{ChatMessage, ChatSteering, ConversationSelection, TeamMessage};
use crate::views::composer::ComposerMessage;

impl AppState {
    #[cfg(feature = "visual-snapshot")]
    pub fn fixture_send_with_files(
        &mut self,
        message: ComposerMessage,
        done: impl FnOnce(&mut Self, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.send_composed(message, done, cx);
    }

    /// Text keeps the draft ID through admission. Attachments are staged before upload.
    pub(crate) fn send_composed(
        &mut self,
        message: ComposerMessage,
        done: impl FnOnce(&mut Self, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        if let Some((scope, _)) = &message.draft
            && self.chat_draft_scope().as_ref() != Some(scope)
        {
            self.last_error = Some("Open the original chat to send this draft.".into());
            done(self, false, cx);
            return;
        }
        if message.attachments.is_empty() {
            self.send_message(
                message.text,
                message.skill_names,
                message.request_id,
                done,
                cx,
            );
        } else {
            self.send_files_to(self.active_peer_bot_id(), message, done, cx);
        }
    }

    /// Sends what was written in the menu bar to Dino, whichever chat the app shows. `done` says
    /// whether the server has it.
    pub(crate) fn send_to_dino(
        &mut self,
        message: ComposerMessage,
        done: impl FnOnce(&mut Self, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        if message.attachments.is_empty() {
            self.send_to_main(
                message.text,
                message.skill_names,
                message.request_id,
                done,
                cx,
            );
        } else {
            self.send_files_to(None, message, done, cx);
        }
    }

    fn send_files_to(
        &mut self,
        peer: Option<String>,
        message: ComposerMessage,
        done: impl FnOnce(&mut Self, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let steering = self
            .conversation_state
            .as_ref()
            .and_then(|s| s.active_run.as_ref())
            .filter(|r| r.is_active())
            .map(|r| ChatSteering::new(&r.id));
        let skill_names = if peer.is_none() {
            message.skill_names.clone()
        } else {
            Vec::new()
        };
        let target = crate::client::cache::sources::DraftTarget::Chat {
            conversation: self.active_conversation_id.clone(),
            peer,
            run_id: steering.as_ref().map(|s| s.run_id.clone()),
            steering_request_id: steering.map(|s| s.request_id),
            skill_names,
        };
        self.stage_attachment_draft(message, target, done, cx);
    }

    pub(crate) fn stage_attachment_draft(
        &mut self,
        message: ComposerMessage,
        target: crate::client::cache::sources::DraftTarget,
        done: impl FnOnce(&mut Self, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(server) = self.server_identity() else {
            self.last_error = Some("Choose a server before sending attachments.".into());
            done(self, false, cx);
            return;
        };
        if let Some((scope, _)) = &message.draft
            && scope != &server.draft_scope_for_target(&target)
        {
            self.last_error = Some("Open the original chat to send this draft.".into());
            done(self, false, cx);
            return;
        }
        let files = message.attachment_paths();
        let draft_id = message.request_id;
        if !self.staging_drafts.insert(draft_id.clone()) {
            done(self, false, cx);
            return;
        }
        let server = serde_json::to_string(&server).expect("server identity serializes");
        let staged_id = draft_id.clone();
        let staging = crate::client::cache::staging::begin();
        self.spawn_tokio(
            cx,
            async move {
                tokio::task::spawn_blocking(move || {
                    let _staging = staging;
                    crate::client::cache::sources::DraftStore::default().create_or_load(
                        &staged_id,
                        &server,
                        target,
                        &message.text,
                        &files,
                    )?;
                    // Quit can tear down the composer before its foreground callback runs.
                    // Retire only the submitted edit, after the outbox owns its own files.
                    if let Some((scope, draft)) = &message.draft
                        && let Err(err) =
                            crate::client::cache::composer::ComposerDraftStore::default()
                                .clear_if_matches(scope, draft)
                    {
                        log::warn!("Could not retire submitted composer draft: {err}");
                    }
                    Ok::<(), anyhow::Error>(())
                })
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())
            },
            move |state, result, cx| {
                state.staging_drafts.remove(&draft_id);
                match result {
                    Ok(_) => {
                        state.attachments_queued = true;
                        state.attachments_revision = state.attachments_revision.wrapping_add(1);
                        done(state, true, cx);
                        state.deliver_attachment_drafts(cx);
                    }
                    Err(err) => {
                        state.last_error = Some(format!("Could not save attachments: {err}"));
                        done(state, false, cx);
                    }
                }
            },
        );
    }

    pub(super) fn deliver_attachment_drafts(&mut self, cx: &mut Context<Self>) {
        if self.delivery_running {
            self.delivery_requested = true;
            return;
        }
        let (Some(api), Some(server)) = (self.api.clone(), self.server_identity()) else {
            return;
        };
        let server_identity = server.clone();
        let server = serde_json::to_string(&server).expect("server identity serializes");
        let remote = self.server_is_remote();
        self.delivery_running = true;
        self.spawn_tokio(
            cx,
            async move {
                crate::client::cache::context::deliver_pending(
                    api,
                    server,
                    remote,
                    crate::client::cache::sources::DraftStore::default(),
                )
                .await
            },
            move |state, result, cx| {
                state.delivery_running = false;
                if state.server_identity().as_ref() != Some(&server_identity) {
                    state.delivery_requested = false;
                    state.deliver_attachment_drafts(cx);
                    return;
                }
                let retry = result.is_err();
                match result {
                    Ok(sent) => {
                        state.attachments_queued = state.delivery_requested;
                        state.attachments_revision = state.attachments_revision.wrapping_add(1);
                        if sent > 0 {
                            state.last_error = None;
                            state.refresh_all(cx);
                            if let Some(feed) = state.feed.clone() {
                                state.runtime.spawn(async move {
                                    feed.refresh().await;
                                });
                            }
                        }
                    }
                    Err(err) => {
                        state.last_error =
                            Some(format!("Attachments saved; retrying delivery: {err}"))
                    }
                }
                if state.delivery_requested {
                    state.delivery_requested = false;
                    state.deliver_attachment_drafts(cx);
                } else if retry && !state.delivery_timer_pending {
                    state.delivery_timer_pending = true;
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(std::time::Duration::from_secs(5))
                            .await;
                        let _ = this.update(cx, |state, cx| {
                            state.delivery_timer_pending = false;
                            state.deliver_attachment_drafts(cx);
                        });
                    })
                    .detach();
                }
            },
        );
    }

    pub fn select_conversation(&mut self, id: impl Into<String>, cx: &mut Context<Self>) {
        let next = id.into();
        if self.active_conversation_id == next {
            return;
        }
        self.active_conversation_id = next;
        let cached = self.server_identity().and_then(|identity| {
            crate::client::cache::app::load_chats(&identity)
                .conversations
                .remove(&self.active_conversation_id)
        });
        if let Some(cached) = cached {
            self.messages = Arc::new(cached.messages);
            self.has_older_messages = cached.has_older;
            self.messages_loaded = true;
        } else {
            self.messages = Arc::new(Vec::new());
            self.has_older_messages = false;
            self.messages_loaded = false;
        }
        self.pending_optimistic_messages.clear();
        self.loading_older_messages = false;
        self.conversation_state = None;
        self.live_draft = None;
        self.main_status_reveal_at = None;
        self.messages_version = self.messages_version.wrapping_add(1);
        self.conv_state_version = self.conv_state_version.wrapping_add(1);
        self.live_draft_version = self.live_draft_version.wrapping_add(1);
        self.last_feed_metadata_refresh = None;
        self.pending_metadata_debounce = false;
        self.feed_error = None;
        self.persist_dev_state();
        self.start_feed(cx);
        cx.notify();
    }

    pub fn load_older_messages(&mut self, cx: &mut Context<Self>) {
        if self.loading_older_messages || !self.has_older_messages {
            return;
        }
        let Some(feed) = self.feed.clone() else {
            return;
        };
        self.loading_older_messages = true;
        cx.notify();
        self.spawn_tokio(
            cx,
            async move { feed.load_older().await },
            |state, result, _| {
                state.loading_older_messages = false;
                if let Err(err) = result {
                    state.last_error = Some(err.message);
                }
            },
        );
    }

    /// Whether a part that hasn't had its first answer (`loaded` false) holds its skeleton: the
    /// server is starting or answering. A failed or stopped server sends nothing, so the part
    /// keeps its plain state rather than a skeleton that never resolves.
    pub fn awaiting_first_answer(&self, loaded: bool) -> bool {
        !loaded
            && matches!(
                self.server_status,
                ServerStatus::Starting | ServerStatus::Ready(_)
            )
    }

    /// Whether the open chat (Home's, or a bot's direct chat) has had its first answer, so an
    /// empty chat shows its empty state rather than a skeleton.
    pub fn chat_history_loaded(&self) -> bool {
        match self.active_peer_bot_id() {
            None => self.messages_loaded,
            Some(bot_id) => self.direct_messages_loaded_for.as_deref() == Some(bot_id.as_str()),
        }
    }

    pub fn refresh_direct_bot_messages(&mut self, agent_id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let target_id = agent_id.clone();
        let conversation_id = format!("bot:{agent_id}");
        let conn_gen = self.connection_generation;
        self.spawn_tokio(
            cx,
            async move { api.conversation_updates(&conversation_id, None).await },
            move |state, result, _| {
                if state.connection_generation != conn_gen
                    || state.active_bot_id.as_deref() != Some(target_id.as_str())
                {
                    return;
                }
                if state.direct_messages_loaded_for.as_deref() != Some(target_id.as_str()) {
                    state.direct_messages_loaded_for = Some(target_id.clone());
                    state.direct_messages_version = state.direct_messages_version.wrapping_add(1);
                }
                if let Ok(updates) = result {
                    let raw = match updates {
                        crate::models::ConversationUpdates::Snapshot { messages, .. } => messages,
                        crate::models::ConversationUpdates::Delta { upserts, .. } => upserts,
                    };
                    let items: Vec<TeamMessage> = raw
                        .into_iter()
                        .filter_map(|dm| chat_message_to_direct(&target_id, &dm.message))
                        .collect();
                    state.store_direct_bot_messages(&target_id, items);
                }
            },
        );
    }

    pub(super) fn store_direct_bot_messages(&mut self, target_id: &str, items: Vec<TeamMessage>) {
        let preview_update = items.last().cloned();
        match &preview_update {
            Some(msg) => {
                self.peer_direct_previews
                    .insert(target_id.to_owned(), msg.clone());
            }
            None => {
                self.peer_direct_previews.remove(target_id);
            }
        }
        if let Some(identity) = self.server_identity() {
            let rt = self.runtime().clone();
            let cached_bot = target_id.to_owned();
            let cached_messages = items.clone();
            crate::client::cache::app::update_chats(&identity, rt.handle(), |chats| {
                chats.put_direct_bot(cached_bot, cached_messages);
            });
            let preview_bot = target_id.to_owned();
            crate::client::cache::app::update_workspace(&identity, rt.handle(), |ws| {
                match preview_update {
                    Some(msg) => {
                        ws.peer_direct_previews.insert(preview_bot, msg);
                    }
                    None => {
                        ws.peer_direct_previews.remove(&preview_bot);
                    }
                }
            });
        }
        let merged = self.apply_optimistic_to_direct_messages(target_id, items);
        if self.direct_bot_messages != merged {
            self.direct_bot_messages = merged;
            self.direct_messages_version = self.direct_messages_version.wrapping_add(1);
        }
    }

    pub fn refresh_conversations(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let conn_gen = self.connection_generation;
        self.spawn_tokio(
            cx,
            async move { api.list_conversations().await },
            move |state, result, cx| match result {
                _ if state.connection_generation != conn_gen => {}
                Ok(mut resp) => {
                    // Paired DMs and desktop peer chats have separate views; Home owns its own feed.
                    resp.items
                        .retain(|c| !matches!(c.source.as_str(), "telegram_dm" | "desktop_peer"));
                    let resolved = ConversationSelection::resolve(
                        Some(&state.active_conversation_id),
                        &resp.items,
                    );
                    let changed = resolved != state.active_conversation_id;
                    if let Some(identity) = state.server_identity() {
                        let cached = resp.items.clone();
                        let rt = state.runtime().clone();
                        crate::client::cache::app::update_workspace(&identity, rt.handle(), |ws| {
                            ws.conversations = Some(cached);
                        });
                    }
                    state.conversations = resp.items;
                    if changed {
                        state.active_conversation_id = resolved;
                        state.start_feed(cx);
                    }
                }
                Err(err) => {
                    if state.conversations.is_empty() {
                        state.last_error = Some(err.message);
                    }
                }
            },
        );
    }

    pub(crate) fn send_message(
        &mut self,
        message: String,
        skill_names: Vec<String>,
        request_id: String,
        done: impl FnOnce(&mut Self, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        if let Some(bot_id) = self.active_peer_bot_id() {
            let Some(api) = self.api.clone() else {
                done(self, false, cx);
                return;
            };
            if message.trim().is_empty() {
                done(self, false, cx);
                return;
            }
            let target_bot = bot_id.clone();
            let peer_feed = self.peer_feed.clone();
            let optimistic_id = format!("optimistic-{}", uuid::Uuid::new_v4());
            let optimistic_msg = TeamMessage {
                id: optimistic_id.clone(),
                from_agent: "operator".to_owned(),
                to_agent: target_bot.clone(),
                content: message.clone(),
                read: true,
                created_at: chrono::Utc::now().to_rfc3339(),
                state: "pending".to_owned(),
                reply_to_message_id: None,
                failure_reason: None,
                kind: None,
                mission_id: None,
                loop_id: None,
                rich_content: None,
            };
            self.pending_optimistic_direct_messages
                .push(OptimisticDirectMessage {
                    bot_id: target_bot.clone(),
                    base_len: self.server_direct_message_count(),
                    message: optimistic_msg.clone(),
                });
            self.direct_bot_messages.push(optimistic_msg);
            self.direct_messages_version = self.direct_messages_version.wrapping_add(1);
            cx.notify();
            self.spawn_tokio(
                cx,
                async move {
                    let res = api
                        .send_direct_message(&bot_id, &message, &request_id)
                        .await?;
                    if let Some(feed) = peer_feed {
                        feed.refresh().await;
                    }
                    Ok::<_, crate::client::ApiError>(res)
                },
                move |state, result, cx| match result {
                    Ok(_) => {
                        state.refresh_direct_bot_messages(target_bot, cx);
                        state.refresh_agents(cx);
                        done(state, true, cx);
                    }
                    Err(err) => {
                        state.remove_optimistic_direct_message(&optimistic_id, cx);
                        state.last_error = Some(err.message);
                        done(state, false, cx);
                    }
                },
            );
            return;
        }
        self.send_to_main(message, skill_names, request_id, done, cx);
    }

    /// Requests stopping the active Main run in the current conversation.
    pub(crate) fn abort_active_run(&mut self, cx: &mut Context<Self>) {
        if self.active_peer_bot_id().is_some() {
            return;
        }
        let Some(run_id) = self
            .conversation_state
            .as_ref()
            .and_then(|s| s.active_run.as_ref())
            .filter(|r| r.is_active())
            .map(|r| r.id.clone())
        else {
            return;
        };
        let Some(api) = self.api.clone() else {
            return;
        };
        let feed = self.feed.clone();
        self.spawn_tokio(
            cx,
            async move {
                api.abort_run(&run_id).await?;
                if let Some(feed) = feed {
                    feed.refresh().await;
                }
                Ok::<_, crate::client::ApiError>(())
            },
            |state, result, _| {
                if let Err(err) = result {
                    state.last_error = Some(err.message);
                }
            },
        );
    }

    /// Sends `message` to Dino in the conversation Home holds. `done` says whether the server
    /// has it.
    pub(crate) fn send_to_main(
        &mut self,
        message: String,
        skill_names: Vec<String>,
        request_id: String,
        done: impl FnOnce(&mut Self, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.api.clone().filter(|_| !message.trim().is_empty()) else {
            done(self, false, cx);
            return;
        };
        let conversation_id = self.active_conversation_id.clone();
        let steering = self
            .conversation_state
            .as_ref()
            .and_then(|s| s.active_run.as_ref())
            .filter(|r| r.is_active())
            .map(|r| ChatSteering::new(&r.id));
        let feed = self.feed.clone();

        let optimistic_id = format!("optimistic-{}", uuid::Uuid::new_v4());
        let optimistic_msg = ChatMessage {
            id: optimistic_id.clone(),
            role: crate::models::ChatRole::User,
            content: message.clone(),
            tool_calls: None,
            rich_content: None,
            thinking: None,
            created_at: Some(chrono::Utc::now().to_rfc3339()),
            trace_id: None,
        };
        self.pending_optimistic_messages.push(OptimisticMessage {
            conversation_id: conversation_id.clone(),
            base_len: self.server_message_count(),
            message: optimistic_msg.clone(),
        });
        let mut next = (*self.messages).clone();
        next.push(optimistic_msg);
        self.messages = Arc::new(next);
        self.messages_version = self.messages_version.wrapping_add(1);
        if crate::theme::motion_allowed(cx) {
            let delay = crate::theme::BOT_STATUS_DELAY;
            self.hold_main_status_until(std::time::Instant::now() + delay);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(delay).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        cx.notify();

        self.spawn_tokio(
            cx,
            async move {
                let run = api
                    .submit_chat(
                        &message,
                        &conversation_id,
                        steering.as_ref(),
                        &skill_names,
                        &request_id,
                    )
                    .await?;
                if let Some(feed) = feed {
                    feed.observe_admission(&run).await;
                    feed.refresh().await;
                }
                Ok::<_, crate::client::ApiError>(run)
            },
            move |state, result, cx| {
                let sent = result.is_ok();
                if let Err(err) = result {
                    state.clear_main_status_hold();
                    state.remove_optimistic_message(&optimistic_id, cx);
                    // No model to run on: the connect panel in place of the chat box says so,
                    // not an error card.
                    let no_model = err.code.as_deref() == Some("provider_error");
                    if no_model {
                        state.refresh_health(cx);
                    }
                    if !(no_model && state.needs_model_provider()) {
                        state.last_error = Some(err.message);
                    }
                }
                done(state, sent, cx);
            },
        );
    }
}
