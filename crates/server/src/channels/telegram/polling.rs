#[path = "callbacks.rs"]
mod callbacks;
#[path = "card_replies.rs"]
mod card_replies;

use std::{
    sync::{Arc, Weak},
    time::Duration,
};

use chrono::Utc;
use sqlx::SqlitePool;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use rushdino_common::{
    models::{LOCAL_CONVERSATION_OWNER_ID, TELEGRAM_DM_SOURCE},
    AppError, Result,
};

use crate::{
    channels::{
        group_membership, ingest, mentioned_usernames, ChannelKind, ChannelPlatform,
        ChannelPlatformRegistry, GroupMembershipChange, InboundMessage,
    },
    runtime_state::RuntimeState,
    state::AppState,
    workers::WorkerSupervisor,
};

use super::{
    client::{TelegramMessage, TelegramUpdate},
    fetch_connection_row,
    pairing::{constant_time_eq_ci, is_bare_start_command, is_unexpired, parse_pairing_code},
    StoredConnectionRow, TelegramManager,
};

#[derive(Clone)]
struct TelegramPollCtx {
    runtime: Weak<RuntimeState>,
    channel_platforms: Weak<ChannelPlatformRegistry>,
    workers: Weak<WorkerSupervisor>,
    telegram: Weak<TelegramManager>,
}

impl TelegramPollCtx {
    fn from_state(state: &AppState) -> Self {
        Self {
            runtime: Arc::downgrade(&state.runtime),
            channel_platforms: Arc::downgrade(&state.channel_platforms),
            workers: Arc::downgrade(&state.workers),
            telegram: Arc::downgrade(&state.telegram),
        }
    }
}

impl TelegramManager {
    pub(super) async fn poll_lock(&self, agent_id: &str) -> Arc<Mutex<()>> {
        self.poll_locks
            .lock()
            .await
            .entry(agent_id.to_owned())
            .or_default()
            .clone()
    }

    async fn poll_once(&self, ctx: &TelegramPollCtx, agent_id: &str) -> Result<usize> {
        let Some(runtime) = ctx.runtime.upgrade() else {
            return Ok(0);
        };
        let lock = self.poll_lock(agent_id).await;
        let _guard = lock.lock().await;
        let Some(token) = self.get_bot_token(agent_id)? else {
            return Ok(0);
        };
        let pool = runtime.pool();
        let Some(row) = fetch_connection_row(pool.as_ref(), agent_id).await? else {
            return Ok(0);
        };
        if !row.enabled {
            return Ok(0);
        }
        let timeout_secs = self.poll_timeout_secs().await;
        let offset = if row.last_update_id > 0 {
            row.last_update_id + 1
        } else {
            0
        };
        let updates = self.get_updates(&token, offset, timeout_secs).await?;
        let count = updates.len();
        if row.state == "error" || row.last_error.is_some() {
            let recovered_state = if row.allowed_chat_id.is_some() {
                "connected"
            } else {
                "pairing"
            };
            sqlx::query(
                "UPDATE bot_telegram_connections
                 SET state = ?2, last_error = NULL, updated_at = ?3
                 WHERE agent_id = ?1",
            )
            .bind(agent_id)
            .bind(recovered_state)
            .bind(Utc::now().to_rfc3339())
            .execute(pool.as_ref())
            .await?;
        }
        for update in updates {
            self.process_update(ctx, &runtime, agent_id, &token, update)
                .await?;
        }
        Ok(count)
    }

    pub(super) async fn spawn_worker(&self, state: &AppState, agent_id: String) {
        let mut workers = self.workers.lock().await;
        if let Some(existing) = workers.remove(&agent_id) {
            existing.abort();
        }
        let ctx = TelegramPollCtx::from_state(state);
        let cancel = state.workers.cancellation_token();
        let worker_agent_id = agent_id.clone();
        let handle = tokio::spawn(async move {
            let reconciliation = async {
                let mut start = 0usize;
                loop {
                    if let (Some(manager), Some(runtime)) =
                        (ctx.telegram.upgrade(), ctx.runtime.upgrade())
                    {
                        let result = tokio::select! {
                            _ = cancel.cancelled() => break,
                            result = manager.reconcile_memberships(&runtime, &worker_agent_id, start) => result,
                        };
                        match result {
                            Ok(next) => start = next,
                            Err(error) => {
                                tracing::warn!(agent_id = %worker_agent_id, error = %error, "telegram membership reconciliation failed")
                            }
                        }
                    } else {
                        break;
                    }
                    tokio::select! {
                        _ = cancel.cancelled() => break,
                        _ = tokio::time::sleep(Duration::from_secs(3600)) => {}
                    }
                }
            };
            let polling = async {
                let mut consecutive_failures = 0u32;
                loop {
                    let Some(manager) = ctx.telegram.upgrade() else {
                        break;
                    };
                    let Some(runtime) = ctx.runtime.upgrade() else {
                        break;
                    };
                    let poll_res = tokio::select! {
                        _ = cancel.cancelled() => break,
                        res = manager.poll_once(&ctx, &worker_agent_id) => res,
                    };
                    drop(manager);
                    match poll_res {
                        Ok(_) => {
                            consecutive_failures = 0;
                        }
                        Err(error) => {
                            consecutive_failures = consecutive_failures.saturating_add(1);
                            let message = error.to_string();
                            tracing::warn!(agent_id = %worker_agent_id, error = %message, "telegram poll failed");
                            let _ = record_poll_error(
                                runtime.pool().as_ref(),
                                &worker_agent_id,
                                &message,
                            )
                            .await;
                            drop(runtime);
                            let backoff_secs = match consecutive_failures {
                                1 => 2,
                                2 => 5,
                                3 => 15,
                                _ => 30,
                            };
                            tokio::select! {
                                _ = cancel.cancelled() => break,
                                _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
                            }
                        }
                    }
                }
            };
            let typing = super::typing::monitor_channels(
                ctx.telegram.clone(),
                ctx.runtime.clone(),
                worker_agent_id.clone(),
                cancel.clone(),
            );
            let replies = card_replies::run(
                ctx.telegram.clone(),
                ctx.runtime.clone(),
                worker_agent_id.clone(),
                cancel.clone(),
            );
            tokio::join!(polling, reconciliation, typing, replies);
        });
        workers.insert(agent_id, handle);
    }

    async fn poll_timeout_secs(&self) -> u64 {
        let base = self.api_base.read().await;
        if base.starts_with("http://127.0.0.1") || base.starts_with("http://localhost") {
            1
        } else {
            25
        }
    }

    async fn process_update(
        &self,
        ctx: &TelegramPollCtx,
        runtime: &RuntimeState,
        agent_id: &str,
        token: &str,
        update: TelegramUpdate,
    ) -> Result<()> {
        let pool = runtime.pool();
        if let Some(callback) = &update.callback_query {
            // A failed acknowledgement must not cause a delivered click to be replayed.
            if let Err(error) = tokio::time::timeout(
                Duration::from_secs(2),
                self.answer_callback_query(token, &callback.id),
            )
            .await
            {
                tracing::debug!(
                    agent_id,
                    ?error,
                    "telegram callback acknowledgement timed out"
                );
            }
            self.process_card_callback(ctx, runtime, agent_id, token, callback)
                .await?;
        } else if let Some(membership) = &update.my_chat_member {
            if matches!(membership.chat.chat_type.as_str(), "group" | "supergroup") {
                if let Some(is_present) = membership.new_chat_member.is_present() {
                    let was_present = membership
                        .old_chat_member
                        .as_ref()
                        .and_then(|member| member.is_present());
                    let change = match (is_present, was_present, membership.from.as_ref()) {
                        (false, _, _) => GroupMembershipChange::Left,
                        (true, Some(false), Some(user))
                            if !user.is_bot
                                && self
                                    .is_operator(pool.as_ref(), &user.id.to_string())
                                    .await? =>
                        {
                            GroupMembershipChange::OperatorInvite
                        }
                        _ => GroupMembershipChange::Present,
                    };
                    group_membership(
                        runtime,
                        agent_id,
                        &membership.chat.id.to_string(),
                        membership.chat.title.as_deref().unwrap_or_default(),
                        change,
                    )
                    .await?;
                }
            }
        } else if let Some(message) = update
            .message
            .as_ref()
            .filter(|m| matches!(m.chat.chat_type.as_str(), "group" | "supergroup"))
        {
            let allow_media = if super::inbound::has_attachment(message) {
                super::inbound::channel_media_allowed(pool.as_ref(), agent_id, message).await?
            } else {
                false
            };
            let media_conv_id = if allow_media {
                self.resolve_channel_conversation_id(pool.as_ref(), agent_id, message)
                    .await?
            } else {
                None
            };
            let home_dir = runtime.config().data_dir.clone();
            if let Some(text) = self
                .inbound_text(
                    &home_dir,
                    media_conv_id.as_deref(),
                    token,
                    message,
                    allow_media,
                )
                .await
            {
                // Acknowledge this account's copy only after its durable receipt or decision.
                // Re-delivery after an interrupted commit is idempotent per speaking bot.
                self.ingest_channel_message(ctx, runtime, agent_id, message, &text)
                    .await?;
            }
        }
        sqlx::query(
            "UPDATE bot_telegram_connections
             SET last_update_id = MAX(last_update_id, ?2), updated_at = ?3
             WHERE agent_id = ?1",
        )
        .bind(agent_id)
        .bind(update.update_id)
        .bind(Utc::now().to_rfc3339())
        .execute(pool.as_ref())
        .await?;

        if update.my_chat_member.is_some() {
            return Ok(());
        }
        let Some(message) = update.message.filter(|m| m.chat.chat_type == "private") else {
            return Ok(());
        };
        if !message.is_human() {
            return Ok(());
        }
        let chat_id = message.chat.id;
        let sender_username = message
            .from
            .as_ref()
            .and_then(|u| u.username.clone())
            .or_else(|| message.chat.username.clone());

        let Some(row) = fetch_connection_row(pool.as_ref(), agent_id).await? else {
            return Ok(());
        };

        if let Some(text) = message
            .text
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
        {
            if self
                .handle_pairing(
                    pool.as_ref(),
                    agent_id,
                    token,
                    &row,
                    chat_id,
                    sender_username.as_deref(),
                    text,
                )
                .await?
            {
                return Ok(());
            }
        }

        let paired = row.allowed_chat_id == Some(chat_id);
        let allow_media = if paired {
            true
        } else if super::inbound::has_attachment(&message) {
            super::inbound::channel_media_allowed(pool.as_ref(), agent_id, &message).await?
        } else {
            false
        };
        let media_conv_id = if paired {
            token
                .split_once(':')
                .and_then(|(id, _)| id.parse::<u64>().ok())
                .map(|account_id| format!("telegram-dm:{agent_id}:{account_id}:{chat_id}"))
        } else if allow_media {
            self.resolve_channel_conversation_id(pool.as_ref(), agent_id, &message)
                .await?
        } else {
            None
        };
        let home_dir = runtime.config().data_dir.clone();
        let Some(text) = self
            .inbound_text(
                &home_dir,
                media_conv_id.as_deref(),
                token,
                &message,
                allow_media,
            )
            .await
        else {
            return Ok(());
        };

        // Any other private chat is a channel, held until the operator reviews it.
        if !paired {
            return self
                .ingest_channel_message(ctx, runtime, agent_id, &message, &text)
                .await;
        }

        let account_id = token
            .split_once(':')
            .and_then(|(id, _)| id.parse::<u64>().ok())
            .ok_or_else(|| AppError::Validation("Invalid Telegram bot account ID.".into()))?;
        if message.message_id > 0 {
            sqlx::query("INSERT OR IGNORE INTO telegram_inbound_messages (bot_id, account_id, chat_id, thread_id, message_id) VALUES (?1, ?2, ?3, '', ?4)")
                .bind(agent_id).bind(account_id.to_string()).bind(chat_id).bind(message.message_id.to_string())
                .execute(pool.as_ref()).await?;
        }

        // Keep Telegram forwards quoted in both the Main and peer source text.
        // The memory tool accepts only unquoted operator prose.
        let forwarded = message.forward_origin.as_ref().map(|_| {
            text.lines()
                .map(|line| format!("> {line}"))
                .collect::<Vec<_>>()
                .join("\n")
        });
        let text = forwarded.as_deref().unwrap_or(&text);
        self.handle_paired_dm(ctx, runtime, agent_id, token, chat_id, text)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn handle_pairing(
        &self,
        pool: &SqlitePool,
        agent_id: &str,
        token: &str,
        row: &StoredConnectionRow,
        chat_id: i64,
        sender_username: Option<&str>,
        text: &str,
    ) -> Result<bool> {
        if let Some(code) = parse_pairing_code(text) {
            let valid_code = row
                .pairing_code
                .as_deref()
                .zip(row.pairing_expires_at.as_deref());
            if let Some((expected, expires_at)) = valid_code {
                if is_unexpired(expires_at) && constant_time_eq_ci(code, expected) {
                    let now_str = Utc::now().to_rfc3339();
                    sqlx::query(
                        "UPDATE bot_telegram_connections
                         SET allowed_chat_id = ?2,
                             allowed_username = ?3,
                             pairing_code = NULL,
                             pairing_expires_at = NULL,
                             state = 'connected',
                             last_error = NULL,
                             last_connected_at = ?4,
                             updated_at = ?4
                         WHERE agent_id = ?1",
                    )
                    .bind(agent_id)
                    .bind(chat_id)
                    .bind(sender_username)
                    .bind(&now_str)
                    .execute(pool)
                    .await?;
                    let bot_label = row
                        .bot_display_name
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .unwrap_or(agent_id);
                    let _ = self
                        .send_text_chunks(
                            token,
                            chat_id,
                            &format!(
                                "Connected to {bot_label} on RushDino. Send a message anytime."
                            ),
                        )
                        .await;
                }
            }
            return Ok(true);
        }

        if row.allowed_chat_id.is_none() && is_bare_start_command(text) {
            let bot_label = row
                .bot_display_name
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(agent_id);
            let _ = self
                .send_text_chunks(
                    token,
                    chat_id,
                    &format!(
                        "Not paired yet. Open RushDino -> {bot_label} -> Connect to Telegram to get a pairing code, then send /pair <CODE>."
                    ),
                )
                .await;
            return Ok(true);
        }

        Ok(false)
    }

    async fn handle_paired_dm(
        &self,
        ctx: &TelegramPollCtx,
        runtime: &RuntimeState,
        agent_id: &str,
        token: &str,
        chat_id: i64,
        text: &str,
    ) -> Result<()> {
        if crate::input_guard::validate_inbound_text(text).is_err() {
            let _ = self
                .send_text_chunks(
                    token,
                    chat_id,
                    "Message rejected by RushDino safety filter.",
                )
                .await;
            return Ok(());
        }

        let Some(engine) = runtime.engine_opt() else {
            let _ = self
                .send_text_chunks(
                    token,
                    chat_id,
                    "RushDino has no connected LLM provider yet. Configure a provider in Settings.",
                )
                .await;
            return Ok(());
        };

        let Some(workers) = ctx.workers.upgrade() else {
            return Ok(());
        };
        // The numeric part identifies the Telegram bot even after its secret rotates.
        let account_id = token
            .split_once(':')
            .and_then(|(id, _)| id.parse::<u64>().ok())
            .ok_or_else(|| AppError::Validation("Invalid Telegram bot account ID.".into()))?;
        let conversation_id = format!("telegram-dm:{agent_id}:{account_id}:{chat_id}");
        rushdino_agent::conversation::ConversationManager::new(runtime.pool())
            .create_user_conversation_with_id(
                &conversation_id,
                &format!("Telegram DM with {agent_id}"),
                LOCAL_CONVERSATION_OWNER_ID,
                TELEGRAM_DM_SOURCE,
            )
            .await?;
        // Execute paired DM turns off the poller task so `poll_once` never blocks on a 120s run.
        let runtime_weak = ctx.runtime.clone();
        let telegram_weak = ctx.telegram.clone();
        let bot_id = agent_id.to_owned();
        let token = token.to_owned();
        let text = text.to_owned();
        workers
            .spawn_cancellable(move |cancel: CancellationToken| async move {
                let work = async {
                    let Some(rt) = runtime_weak.upgrade() else {
                        return;
                    };
                    let reply_text = if engine.agent_manager().is_main(&bot_id) {
                        let turn = async {
                            match run_main_turn(&engine, &conversation_id, &text).await {
                                Ok(content) => content,
                                Err(error) => format!("Failed to reach Dino: {error}"),
                            }
                        };
                        super::typing::while_writing_reply(
                            telegram_weak.clone(),
                            token.clone(),
                            chat_id,
                            None,
                            rt.live_stream_bus(),
                            conversation_id.clone(),
                            turn,
                        )
                        .await
                    } else {
                        match run_peer_turn(
                            &rt, &engine, &bot_id, &conversation_id, &text,
                            (telegram_weak.clone(), token.clone(), chat_id),
                        ).await {
                            Ok(content) => content,
                            Err(error) => format!("Failed to reach {bot_id}: {error}"),
                        }
                    };
                    if reply_text.trim().eq_ignore_ascii_case(rushdino_agent::channel_turn::NO_REPLY) {
                        return;
                    }
                    let final_reply = if reply_text.trim().is_empty() {
                        "Done (no text reply produced).".to_owned()
                    } else {
                        reply_text
                    };
                    let Some(telegram) = telegram_weak.upgrade() else {
                        return;
                    };
                    if let Err(error) = telegram
                        .send_text_chunks(&token, chat_id, &final_reply)
                        .await
                    {
                        tracing::warn!(agent_id = %bot_id, error = %error, "failed to deliver Telegram reply");
                    }
                };
                tokio::select! {
                    _ = cancel.cancelled() => {}
                    _ = work => {}
                }
            })
            .await;
        Ok(())
    }
}

impl TelegramManager {
    async fn resolve_channel_conversation_id(
        &self,
        pool: &SqlitePool,
        agent_id: &str,
        message: &TelegramMessage,
    ) -> Result<Option<String>> {
        let topic = (message.chat.chat_type == "supergroup" && message.is_topic_message)
            .then_some(message.message_thread_id)
            .flatten();
        let kind = match (message.chat.chat_type.as_str(), topic) {
            ("private", _) => ChannelKind::Dm,
            (_, Some(_)) => ChannelKind::Topic,
            _ => ChannelKind::Group,
        };
        let title = match kind {
            ChannelKind::Dm => message
                .from
                .as_ref()
                .map(|u| u.display_name())
                .unwrap_or_default(),
            _ => message.chat.title.clone().unwrap_or_default(),
        };
        let thread_id = topic.map(|id| id.to_string()).unwrap_or_default();
        let chat_id = message.chat.id.to_string();
        let channel = crate::channels::membership::observe_chat(
            pool,
            crate::channels::membership::ObservedChat {
                platform: "telegram",
                chat_id: &chat_id,
                thread_id: &thread_id,
                kind,
                title: &title,
            },
            agent_id,
            false,
        )
        .await?;
        let conversation_id: Option<String> =
            sqlx::query_scalar("SELECT conversation_id FROM channels WHERE id = ?1")
                .bind(&channel.id)
                .fetch_optional(pool)
                .await?;
        Ok(conversation_id)
    }

    /// Hands a message from a channel to the gateway in its platform-neutral shape.
    async fn ingest_channel_message(
        &self,
        ctx: &TelegramPollCtx,
        runtime: &RuntimeState,
        agent_id: &str,
        message: &TelegramMessage,
        text: &str,
    ) -> Result<()> {
        let Some(platforms) = ctx.channel_platforms.upgrade() else {
            return Ok(());
        };
        let Some(sender) = message.from.as_ref() else {
            return Ok(());
        };
        let topic = (message.chat.chat_type == "supergroup" && message.is_topic_message)
            .then_some(message.message_thread_id)
            .flatten();
        let kind = match (message.chat.chat_type.as_str(), topic) {
            ("private", _) => ChannelKind::Dm,
            (_, Some(_)) => ChannelKind::Topic,
            _ => ChannelKind::Group,
        };
        let title = match kind {
            ChannelKind::Dm => sender.display_name(),
            _ => message.chat.title.clone().unwrap_or_default(),
        };
        let sender_is_operator = self
            .is_operator(runtime.pool().as_ref(), &sender.id.to_string())
            .await?;
        let reply_to = message.reply_to_message.as_deref();
        let inbound = InboundMessage {
            platform: "telegram",
            bot_id: agent_id.to_owned(),
            chat_id: message.chat.id.to_string(),
            thread_id: topic.map(|id| id.to_string()).unwrap_or_default(),
            kind,
            title,
            message_id: message.message_id.to_string(),
            sender_user_id: sender.id.to_string(),
            sender_name: sender.display_name(),
            sender_username: sender.username.clone(),
            sender_is_operator,
            indirect: message.forward_origin.is_some() || message.text.is_none(),
            text: text.to_owned(),
            mentions: mentioned_usernames(message.human_text().unwrap_or_default()),
            reply_to_username: reply_to
                .and_then(|reply| reply.from.as_ref())
                .filter(|from| from.is_bot)
                .and_then(|from| from.username.as_deref())
                .map(str::to_ascii_lowercase),
            reply_to_message_id: reply_to.map(|reply| reply.message_id.to_string()),
        };
        let outcome = ingest(runtime, &platforms, inbound).await?;
        tracing::debug!(agent_id, ?outcome, "telegram channel message");
        Ok(())
    }
}

async fn record_poll_error(pool: &SqlitePool, agent_id: &str, message: &str) -> Result<()> {
    sqlx::query(
        "UPDATE bot_telegram_connections
         SET state = 'error', last_error = ?2, updated_at = ?3
         WHERE agent_id = ?1",
    )
    .bind(agent_id)
    .bind(message)
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

async fn run_main_turn(
    engine: &Arc<rushdino_agent::AgentEngine>,
    conversation_id: &str,
    text: &str,
) -> Result<String> {
    let session_id = Uuid::new_v4().to_string();
    let (_run, result_rx) = engine
        .submit_http_run_with_overrides(&session_id, conversation_id, text, Default::default())
        .await?;
    let output = result_rx
        .await
        .map_err(|err| AppError::Agent(format!("run result channel dropped: {err}")))?
        .map_err(AppError::Agent)?;
    Ok(output.response.content)
}

async fn run_peer_turn(
    runtime: &RuntimeState,
    engine: &rushdino_agent::AgentEngine,
    agent_id: &str,
    conversation_id: &str,
    text: &str,
    typing: (Weak<TelegramManager>, String, i64),
) -> Result<String> {
    let record = engine
        .assign_telegram_dm_to_agent(
            rushdino_agent::AssignWorkInput {
                agent_id: agent_id.to_owned(),
                message: text.to_owned(),
            },
            conversation_id,
        )
        .await?;
    let queue_key: String =
        sqlx::query_scalar("SELECT queue_key FROM agent_messages WHERE id = ?1")
            .bind(&record.assignment_id)
            .fetch_optional(runtime.pool().as_ref())
            .await?
            .unwrap_or_default();
    let peer_conv_id =
        rushdino_agent::agent_message_store::inbox_conversation_id(agent_id, &queue_key);
    let wait = wait_for_assignment(runtime, agent_id, &record.assignment_id);
    super::typing::while_writing_reply(
        typing.0,
        typing.1,
        typing.2,
        None,
        runtime.live_stream_bus(),
        peer_conv_id,
        wait,
    )
    .await
}

async fn wait_for_assignment(
    runtime: &RuntimeState,
    agent_id: &str,
    assignment_id: &str,
) -> Result<String> {
    let notify = runtime.agent_runtime().inbox_notify();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
    loop {
        let notified = notify.notified();
        tokio::pin!(notified);
        if let Some(content) = sqlx::query_scalar::<_, String>(
            "SELECT content FROM agent_messages
             WHERE reply_to_message_id = ?1
             ORDER BY created_at DESC LIMIT 1",
        )
        .bind(assignment_id)
        .fetch_optional(runtime.pool().as_ref())
        .await?
        {
            return Ok(content);
        }

        if let Some((msg_state, failure_reason)) = sqlx::query_as::<_, (String, Option<String>)>(
            "SELECT state, failure_reason FROM agent_messages WHERE id = ?1",
        )
        .bind(assignment_id)
        .fetch_optional(runtime.pool().as_ref())
        .await?
        {
            if msg_state == "failed" {
                let reason = failure_reason.unwrap_or_else(|| "task failed".to_owned());
                return Err(AppError::Agent(reason));
            }
        }

        if tokio::time::Instant::now() >= deadline {
            return Ok(format!(
                "Assigned to {agent_id} (still running in RushDino)."
            ));
        }
        tokio::select! {
            _ = notified.as_mut() => {}
            _ = tokio::time::sleep(Duration::from_secs(1)) => {}
        }
    }
}
