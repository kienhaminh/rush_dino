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
        if self.require_enabled().is_err() {
            return;
        }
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
        let update_id = update.update_id;
        self.process_private_update(ctx, runtime, agent_id, token, update)
            .await?;
        sqlx::query(
            "UPDATE bot_telegram_connections
             SET last_update_id = MAX(last_update_id, ?2), updated_at = ?3
             WHERE agent_id = ?1",
        )
        .bind(agent_id)
        .bind(update_id)
        .bind(Utc::now().to_rfc3339())
        .execute(pool.as_ref())
        .await?;

        Ok(())
    }

    async fn process_private_update(
        &self,
        ctx: &TelegramPollCtx,
        runtime: &RuntimeState,
        agent_id: &str,
        token: &str,
        update: TelegramUpdate,
    ) -> Result<()> {
        let pool = runtime.pool();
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
                .map(|account_id| {
                    dm_address(agent_id, account_id, chat_id, message.message_thread_id)
                })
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

        // Keep Telegram forwards quoted in the source text.
        // The memory tool accepts only unquoted operator prose.
        let forwarded = message.forward_origin.as_ref().map(|_| {
            text.lines()
                .map(|line| format!("> {line}"))
                .collect::<Vec<_>>()
                .join("\n")
        });
        let text = forwarded.as_deref().unwrap_or(&text);
        self.handle_paired_dm(
            ctx,
            runtime,
            agent_id,
            token,
            &message,
            text,
            update.update_id,
        )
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

    #[allow(clippy::too_many_arguments)]
    async fn handle_paired_dm(
        &self,
        ctx: &TelegramPollCtx,
        runtime: &RuntimeState,
        agent_id: &str,
        token: &str,
        message: &TelegramMessage,
        text: &str,
        update_id: i64,
    ) -> Result<()> {
        let chat_id = message.chat.id;
        let message_id = message.message_id;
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

        let workers = ctx
            .workers
            .upgrade()
            .ok_or_else(|| AppError::Agent("Telegram worker stopped".into()))?;
        // The numeric part identifies the Telegram bot even after its secret rotates.
        let account_id = token
            .split_once(':')
            .and_then(|(id, _)| id.parse::<u64>().ok())
            .ok_or_else(|| AppError::Validation("Invalid Telegram bot account ID.".into()))?;
        let conversation_id = dm_address(agent_id, account_id, chat_id, message.message_thread_id);
        rushdino_agent::conversation::ConversationManager::new(runtime.pool())
            .create_user_conversation_with_id(
                &conversation_id,
                &format!("Telegram DM with {agent_id}"),
                LOCAL_CONVERSATION_OWNER_ID,
                TELEGRAM_DM_SOURCE,
            )
            .await?;
        let task_allowed = message_id > 0
            && message.message_thread_id.is_none()
            && !message.is_topic_message
            && message.forward_origin.is_none()
            && message.text.is_some()
            && message
                .from
                .as_ref()
                .is_some_and(|f| !f.is_bot && f.id == chat_id);
        let origin = rushdino_agent::tasks::TaskOrigin {
            channel: "telegram_dm".into(),
            account_id: Some(account_id.to_string()),
            conversation_id: conversation_id.clone(),
            thread_id: message.message_thread_id.map(|thread| thread.to_string()),
            source_message_id: if message_id > 0 {
                message_id.to_string()
            } else {
                format!("update-{update_id}")
            },
            requester_id: chat_id.to_string(),
            reply_bot_id: agent_id.to_owned(),
        };
        // Old installations also have this receipt. It never expires with run history.
        let admitted: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM telegram_inbound_messages
            WHERE bot_id=? AND account_id=? AND chat_id=? AND thread_id=? AND message_id=?)",
        )
        .bind(agent_id)
        .bind(account_id.to_string())
        .bind(chat_id)
        .bind(origin.thread_id.as_deref().unwrap_or_default())
        .bind(&origin.source_message_id)
        .fetch_one(runtime.pool().as_ref())
        .await?;
        if admitted {
            return Ok(());
        }
        if task_allowed {
            if let Some(parent) = message.reply_to_message.as_deref().filter(|p| {
                p.chat.id == chat_id
                    && p.from
                        .as_ref()
                        .is_some_and(|f| f.is_bot && f.id as u64 == account_id)
            }) {
                if crate::channels::task_delivery::answer(
                    runtime.pool().as_ref(),
                    origin.clone(),
                    &chat_id.to_string(),
                    &parent.message_id.to_string(),
                    text,
                )
                .await?
                {
                    return Ok(());
                }
            }
        }
        // The cursor advances only after the run and return address commit together.
        if matches!(
            engine
                .start_telegram_run(&origin, text, task_allowed)
                .await?,
            rushdino_agent::AtomicRunAdmission::Replayed(_)
        ) {
            return Ok(());
        }
        let telegram = ctx.telegram.clone();
        let thread = message.message_thread_id;
        let token = token.to_owned();
        let bus = runtime.live_stream_bus();
        let pool = runtime.pool();
        workers.spawn_cancellable(move |cancel:CancellationToken| async move {
            let work=async {
                loop {
                    let active=sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM telegram_dm_replies d JOIN runtime_runs r ON r.id=d.run_id
                        WHERE d.conversation_id=? AND d.message_id=? AND d.state='pending' AND r.state NOT IN ('completed','aborted'))")
                        .bind(&origin.conversation_id).bind(&origin.source_message_id).fetch_one(pool.as_ref()).await;
                    if !matches!(active,Ok(true)) {break;}
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
            };
            tokio::select! {
                _ = cancel.cancelled()=>{}
                _ = super::typing::while_writing_reply(telegram,token,chat_id,thread,bus,conversation_id,work)=>{}
            }
        }).await;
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
            indirect: message.forward_origin.is_some()
                || message.text.is_none()
                || !message.is_human(),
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

fn dm_address(bot: &str, account: u64, chat: i64, thread: Option<i64>) -> String {
    let root = format!("telegram-dm:{bot}:{account}:{chat}");
    if let Some(thread) = thread {
        format!("{root}:{thread}")
    } else {
        root
    }
}
