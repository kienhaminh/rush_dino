use std::{sync::Arc, time::Duration};

use chrono::Utc;
use sqlx::SqlitePool;
use tokio::sync::Mutex;
use uuid::Uuid;

use rushdino_agent::agent_manager::MAIN_BOT_ID;
use rushdino_common::{
    models::{DESKTOP_CONVERSATION_ID, LOCAL_CONVERSATION_OWNER_ID},
    AppError, Result,
};
use rushdino_security::{
    taint::TaintLevel,
    validation::{check_body_size, scan_prompt_injection},
};

use crate::state::AppState;

use crate::channels::{ingest, mentioned_usernames, ChannelKind, InboundMessage};

use super::{
    client::{TelegramMessage, TelegramUpdate},
    fetch_connection_row, load_bot_token,
    pairing::{constant_time_eq_ci, is_bare_start_command, is_unexpired, parse_pairing_code},
    TelegramManager,
};

impl TelegramManager {
    pub async fn poll_once(&self, state: &AppState, agent_id: &str) -> Result<usize> {
        let lock = {
            let mut locks = self.poll_locks.lock().await;
            locks
                .entry(agent_id.to_owned())
                .or_insert_with(|| Arc::new(Mutex::new(())))
                .clone()
        };
        let _guard = lock.lock().await;
        let Some(token) = load_bot_token(&state.credentials_path, agent_id)? else {
            return Ok(0);
        };
        let Some(row) = fetch_connection_row(state.pool().as_ref(), agent_id).await? else {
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
            .execute(state.pool().as_ref())
            .await?;
        }
        for update in updates {
            self.process_update(state, agent_id, &token, update).await?;
        }
        Ok(count)
    }

    pub(super) async fn spawn_worker(&self, state: AppState, agent_id: String) {
        let mut workers = self.workers.lock().await;
        if let Some(existing) = workers.remove(&agent_id) {
            existing.abort();
        }
        let manager = state.telegram.clone();
        let worker_agent_id = agent_id.clone();
        let handle = tokio::spawn(async move {
            let mut consecutive_failures = 0u32;
            loop {
                match manager.poll_once(&state, &worker_agent_id).await {
                    Ok(_) => {
                        consecutive_failures = 0;
                    }
                    Err(error) => {
                        consecutive_failures = consecutive_failures.saturating_add(1);
                        let message = error.to_string();
                        tracing::warn!(agent_id = %worker_agent_id, error = %message, "telegram poll failed");
                        let _ =
                            record_poll_error(state.pool().as_ref(), &worker_agent_id, &message)
                                .await;
                        let backoff_secs = match consecutive_failures {
                            1 => 2,
                            2 => 5,
                            3 => 15,
                            _ => 30,
                        };
                        tokio::time::sleep(Duration::from_secs(backoff_secs)).await;
                    }
                }
            }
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
        state: &AppState,
        agent_id: &str,
        token: &str,
        update: TelegramUpdate,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE bot_telegram_connections
             SET last_update_id = MAX(last_update_id, ?2), updated_at = ?3
             WHERE agent_id = ?1",
        )
        .bind(agent_id)
        .bind(update.update_id)
        .bind(Utc::now().to_rfc3339())
        .execute(state.pool().as_ref())
        .await?;

        let Some(message) = update.message else {
            return Ok(());
        };
        // Bots, ours included, are never input (docs/features/channels.md#channels).
        if message.from.as_ref().is_some_and(|user| user.is_bot) {
            return Ok(());
        }
        let chat_type = message.chat.chat_type.as_str();
        if !matches!(chat_type, "private" | "group" | "supergroup") {
            return Ok(());
        }
        let Some(text) = message
            .text
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return Ok(());
        };
        let chat_id = message.chat.id;
        let sender_username = message
            .from
            .as_ref()
            .and_then(|u| u.username.clone())
            .or_else(|| message.chat.username.clone());

        let Some(row) = fetch_connection_row(state.pool().as_ref(), agent_id).await? else {
            return Ok(());
        };

        // Every chat but the operator's paired DM is a channel.
        if chat_type != "private" {
            return self
                .ingest_channel_message(state, agent_id, &message, text)
                .await;
        }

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
                    .bind(sender_username.as_deref())
                    .bind(&now_str)
                    .execute(state.pool().as_ref())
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
            return Ok(());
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
            return Ok(());
        }

        // Any other private chat is a channel, held until the operator reviews it.
        if row.allowed_chat_id != Some(chat_id) {
            return self
                .ingest_channel_message(state, agent_id, &message, text)
                .await;
        }

        if check_body_size(text.len()).is_err()
            || scan_prompt_injection(text).taint >= TaintLevel::Malicious
        {
            let _ = self
                .send_text_chunks(
                    token,
                    chat_id,
                    "Message rejected by RushDino safety filter.",
                )
                .await;
            return Ok(());
        }

        let Some(engine) = state.engine_opt() else {
            let _ = self
                .send_text_chunks(
                    token,
                    chat_id,
                    "RushDino has no connected LLM provider yet. Configure a provider in Settings.",
                )
                .await;
            return Ok(());
        };

        let reply_text = if agent_id == MAIN_BOT_ID {
            match run_main_turn(state, &engine, text).await {
                Ok(content) => content,
                Err(error) => format!("Failed to reach Dino: {error}"),
            }
        } else {
            match run_peer_turn(state, &engine, agent_id, text).await {
                Ok(content) => content,
                Err(error) => format!("Failed to reach {agent_id}: {error}"),
            }
        };

        let final_reply = if reply_text.trim().is_empty() {
            "Done (no text reply produced).".to_owned()
        } else {
            reply_text
        };
        if let Err(error) = self.send_text_chunks(token, chat_id, &final_reply).await {
            tracing::warn!(agent_id = %agent_id, error = %error, "failed to deliver Telegram reply");
        }
        Ok(())
    }
}

impl TelegramManager {
    /// Hands a message from a channel to the gateway in its platform-neutral shape.
    async fn ingest_channel_message(
        &self,
        state: &AppState,
        agent_id: &str,
        message: &TelegramMessage,
        text: &str,
    ) -> Result<()> {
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
        let sender_is_operator: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM bot_telegram_connections WHERE allowed_chat_id = ?1)",
        )
        .bind(sender.id)
        .fetch_one(state.pool().as_ref())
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
            text: text.to_owned(),
            mentions: mentioned_usernames(text),
            reply_to_username: reply_to
                .and_then(|reply| reply.from.as_ref())
                .filter(|from| from.is_bot)
                .and_then(|from| from.username.as_deref())
                .map(str::to_ascii_lowercase),
            reply_to_message_id: reply_to.map(|reply| reply.message_id.to_string()),
        };
        match ingest(state, inbound).await {
            Ok(outcome) => {
                tracing::debug!(agent_id, ?outcome, "telegram channel message");
                Ok(())
            }
            Err(error) => {
                tracing::warn!(agent_id, %error, "telegram channel message not routed");
                Ok(())
            }
        }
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
    state: &AppState,
    engine: &Arc<rushdino_agent::AgentEngine>,
    text: &str,
) -> Result<String> {
    rushdino_agent::conversation::ConversationManager::new(state.pool())
        .create_user_conversation_with_id("desktop", "Desktop", "local", "desktop")
        .await?;
    engine
        .get_owned_conversation(LOCAL_CONVERSATION_OWNER_ID, DESKTOP_CONVERSATION_ID)
        .await?;
    let session_id = Uuid::new_v4().to_string();
    let (_run, result_rx) = engine
        .submit_http_run_with_overrides(
            &session_id,
            DESKTOP_CONVERSATION_ID,
            text,
            Default::default(),
        )
        .await?;
    let output = result_rx
        .await
        .map_err(|err| AppError::Agent(format!("run result channel dropped: {err}")))?
        .map_err(AppError::Agent)?;
    Ok(output.response.content)
}

async fn run_peer_turn(
    state: &AppState,
    engine: &rushdino_agent::AgentEngine,
    agent_id: &str,
    text: &str,
) -> Result<String> {
    let record = engine
        .assign_work_to_agent(rushdino_agent::AssignWorkInput {
            agent_id: agent_id.to_owned(),
            message: text.to_owned(),
        })
        .await?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
    loop {
        if let Some(content) = sqlx::query_scalar::<_, String>(
            "SELECT content FROM agent_messages
             WHERE reply_to_message_id = ?1
             ORDER BY created_at DESC LIMIT 1",
        )
        .bind(&record.assignment_id)
        .fetch_optional(state.pool().as_ref())
        .await?
        {
            return Ok(content);
        }

        if let Some((msg_state, failure_reason)) = sqlx::query_as::<_, (String, Option<String>)>(
            "SELECT state, failure_reason FROM agent_messages WHERE id = ?1",
        )
        .bind(&record.assignment_id)
        .fetch_optional(state.pool().as_ref())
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
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}
