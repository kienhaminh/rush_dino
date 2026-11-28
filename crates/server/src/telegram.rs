//! Per-bot Telegram Bot API connection, one-time DM pairing, and background long-polling.

use std::{
    collections::HashMap,
    sync::{atomic::Ordering, Arc},
    time::Duration,
};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use tokio::{
    sync::{Mutex, RwLock},
    task::JoinHandle,
};
use uuid::Uuid;

use rushdino_agent::agent_manager::MAIN_BOT_ID;
use rushdino_common::{
    models::{DESKTOP_CONVERSATION_ID, LOCAL_CONVERSATION_OWNER_ID},
    AppError, CredentialsConfig, Result,
};
use rushdino_security::{
    taint::TaintLevel,
    validation::{check_body_size, scan_prompt_injection},
};

use crate::state::AppState;

const TELEGRAM_API_DEFAULT_BASE: &str = "https://api.telegram.org";
const TELEGRAM_MAX_MESSAGE_CHARS: usize = 4000;
const PAIRING_TTL_MINUTES: i64 = 10;
const PAIRING_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BotTelegramStatus {
    pub agent_id: String,
    pub connected: bool,
    pub state: String,
    pub bot_username: Option<String>,
    pub bot_display_name: Option<String>,
    pub paired: bool,
    pub allowed_chat_id: Option<i64>,
    pub allowed_username: Option<String>,
    pub pairing_code: Option<String>,
    pub pairing_expires_at: Option<String>,
    pub last_error: Option<String>,
    pub last_connected_at: Option<String>,
    pub token_configured: bool,
}

#[derive(Debug, Deserialize)]
struct TelegramApiResponse<T> {
    ok: bool,
    result: Option<T>,
    error_code: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct TelegramBotIdentity {
    pub username: Option<String>,
    pub first_name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramUpdate {
    pub update_id: i64,
    pub message: Option<TelegramMessage>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramMessage {
    pub chat: TelegramChat,
    pub from: Option<TelegramUser>,
    pub text: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramChat {
    pub id: i64,
    #[serde(rename = "type")]
    pub chat_type: String,
    pub username: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramUser {
    #[serde(default)]
    pub is_bot: bool,
    pub username: Option<String>,
}

struct StoredConnectionRow {
    enabled: bool,
    bot_username: Option<String>,
    bot_display_name: Option<String>,
    allowed_chat_id: Option<i64>,
    allowed_username: Option<String>,
    pairing_code: Option<String>,
    pairing_expires_at: Option<String>,
    last_update_id: i64,
    state: String,
    last_error: Option<String>,
    last_connected_at: Option<String>,
}

pub struct TelegramManager {
    client: reqwest::Client,
    api_base: Arc<RwLock<String>>,
    workers: Mutex<HashMap<String, JoinHandle<()>>>,
    poll_locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
}

impl Default for TelegramManager {
    fn default() -> Self {
        Self::new()
    }
}

impl TelegramManager {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(35))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            client,
            api_base: Arc::new(RwLock::new(TELEGRAM_API_DEFAULT_BASE.to_owned())),
            workers: Mutex::new(HashMap::new()),
            poll_locks: Mutex::new(HashMap::new()),
        }
    }

    pub async fn set_api_base_for_tests(&self, base: &str) {
        *self.api_base.write().await = base.trim_end_matches('/').to_owned();
    }

    pub async fn get_connection(
        &self,
        state: &AppState,
        agent_id: &str,
    ) -> Result<BotTelegramStatus> {
        ensure_bot_exists(state.pool().as_ref(), agent_id).await?;
        let token_configured = load_bot_token(&state.credentials_path, agent_id)?.is_some();
        let row = fetch_connection_row(state.pool().as_ref(), agent_id).await?;
        Ok(build_status(agent_id, row.as_ref(), token_configured))
    }

    pub async fn connect(
        &self,
        state: &AppState,
        agent_id: &str,
        raw_token: Option<String>,
    ) -> Result<BotTelegramStatus> {
        ensure_bot_exists(state.pool().as_ref(), agent_id).await?;
        let token = match raw_token {
            Some(candidate) if !candidate.trim().is_empty() => validate_token_format(&candidate)?,
            _ => load_bot_token(&state.credentials_path, agent_id)?
                .ok_or_else(|| AppError::Validation("Enter a Telegram bot token from @BotFather.".into()))?,
        };

        let identity = self.get_me(&token).await?;
        let token_changed = save_bot_token(state, agent_id, &token).await?;

        let now = Utc::now();
        let now_str = now.to_rfc3339();
        let new_code = generate_pairing_code();
        let new_expiry = (now + chrono::Duration::minutes(PAIRING_TTL_MINUTES)).to_rfc3339();

        let pool = state.pool();
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        let existing_paired: Option<(Option<i64>, Option<String>, i64)> = sqlx::query_as(
            "SELECT allowed_chat_id, allowed_username, last_update_id FROM bot_telegram_connections WHERE agent_id = ?1",
        )
        .bind(agent_id)
        .fetch_optional(&mut *tx)
        .await?;

        let keep_pairing = !token_changed
            && existing_paired
                .as_ref()
                .is_some_and(|(chat_id, _, _)| chat_id.is_some());
        let (allowed_chat_id, allowed_username, pairing_code, pairing_expires_at, conn_state, last_update_id) =
            if keep_pairing {
                let (chat_id, username, cursor) = existing_paired.unwrap_or((None, None, 0));
                (chat_id, username, None, None, "connected", cursor)
            } else {
                let cursor = if token_changed {
                    0
                } else {
                    existing_paired.map_or(0, |(_, _, cursor)| cursor)
                };
                (
                    None,
                    None,
                    Some(new_code.as_str()),
                    Some(new_expiry.as_str()),
                    "pairing",
                    cursor,
                )
            };

        sqlx::query(
            "INSERT INTO bot_telegram_connections (
                agent_id, enabled, bot_username, bot_display_name,
                allowed_chat_id, allowed_username, pairing_code, pairing_expires_at,
                last_update_id, state, last_error, last_connected_at, created_at, updated_at
             ) VALUES (?1, 1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL, ?10, ?11, ?11)
             ON CONFLICT(agent_id) DO UPDATE SET
                enabled = 1,
                bot_username = excluded.bot_username,
                bot_display_name = excluded.bot_display_name,
                allowed_chat_id = excluded.allowed_chat_id,
                allowed_username = excluded.allowed_username,
                pairing_code = excluded.pairing_code,
                pairing_expires_at = excluded.pairing_expires_at,
                last_update_id = excluded.last_update_id,
                state = excluded.state,
                last_error = NULL,
                last_connected_at = COALESCE(excluded.last_connected_at, bot_telegram_connections.last_connected_at),
                updated_at = excluded.updated_at",
        )
        .bind(agent_id)
        .bind(identity.username.as_deref())
        .bind(identity.first_name.as_str())
        .bind(allowed_chat_id)
        .bind(allowed_username.as_deref())
        .bind(pairing_code)
        .bind(pairing_expires_at)
        .bind(last_update_id)
        .bind(conn_state)
        .bind(keep_pairing.then_some(now_str.as_str()))
        .bind(now_str.as_str())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;

        if state.runtime.engine_background_enabled.load(Ordering::Acquire) {
            self.spawn_worker(state.clone(), agent_id.to_owned()).await;
        }
        self.get_connection(state, agent_id).await
    }

    pub async fn regenerate_pairing(
        &self,
        state: &AppState,
        agent_id: &str,
    ) -> Result<BotTelegramStatus> {
        ensure_bot_exists(state.pool().as_ref(), agent_id).await?;
        if load_bot_token(&state.credentials_path, agent_id)?.is_none() {
            return Err(AppError::Validation(
                "Connect a Telegram bot token first.".into(),
            ));
        }

        let now = Utc::now();
        let now_str = now.to_rfc3339();
        let code = generate_pairing_code();
        let expires_at = (now + chrono::Duration::minutes(PAIRING_TTL_MINUTES)).to_rfc3339();

        let affected = sqlx::query(
            "UPDATE bot_telegram_connections
             SET enabled = 1,
                 allowed_chat_id = NULL,
                 allowed_username = NULL,
                 pairing_code = ?2,
                 pairing_expires_at = ?3,
                 state = 'pairing',
                 last_error = NULL,
                 updated_at = ?4
             WHERE agent_id = ?1",
        )
        .bind(agent_id)
        .bind(&code)
        .bind(&expires_at)
        .bind(&now_str)
        .execute(state.pool().as_ref())
        .await?
        .rows_affected();

        if affected == 0 {
            return Err(AppError::Validation(
                "Connect a Telegram bot token first.".into(),
            ));
        }

        if state.runtime.engine_background_enabled.load(Ordering::Acquire) {
            self.spawn_worker(state.clone(), agent_id.to_owned()).await;
        }
        self.get_connection(state, agent_id).await
    }

    pub async fn disconnect(
        &self,
        state: &AppState,
        agent_id: &str,
    ) -> Result<BotTelegramStatus> {
        ensure_bot_exists(state.pool().as_ref(), agent_id).await?;
        self.cleanup_deleted_bot(state, agent_id).await?;
        Ok(build_status(agent_id, None, false))
    }

    pub async fn cleanup_deleted_bot(&self, state: &AppState, agent_id: &str) -> Result<()> {
        if let Some(handle) = self.workers.lock().await.remove(agent_id) {
            handle.abort();
        }
        self.poll_locks.lock().await.remove(agent_id);
        remove_bot_token(state, agent_id).await?;
        sqlx::query("DELETE FROM bot_telegram_connections WHERE agent_id = ?1")
            .bind(agent_id)
            .execute(state.pool().as_ref())
            .await?;
        Ok(())
    }

    pub async fn start_all_workers(&self, state: &AppState) -> Result<()> {
        let credentials = CredentialsConfig::load_from_path(&state.credentials_path)?;
        let rows: Vec<String> =
            sqlx::query_scalar("SELECT agent_id FROM bot_telegram_connections WHERE enabled = 1")
                .fetch_all(state.pool().as_ref())
                .await?;
        for agent_id in rows {
            if credentials
                .telegram_bot_tokens
                .get(&agent_id)
                .is_some_and(|token| !token.trim().is_empty())
            {
                self.spawn_worker(state.clone(), agent_id).await;
            }
        }
        Ok(())
    }

    pub async fn shutdown(&self) {
        let handles: Vec<JoinHandle<()>> = self
            .workers
            .lock()
            .await
            .drain()
            .map(|(_, handle)| handle)
            .collect();
        for handle in handles {
            handle.abort();
        }
    }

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

    async fn spawn_worker(&self, state: AppState, agent_id: String) {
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
                        let _ = record_poll_error(state.pool().as_ref(), &worker_agent_id, &message)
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
        if message.chat.chat_type != "private" {
            return Ok(());
        }
        if message.from.as_ref().is_some_and(|user| user.is_bot) {
            return Ok(());
        }
        let Some(text) = message.text.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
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

        if let Some(code) = parse_pairing_code(text) {
            let valid_code = row.pairing_code.as_deref().zip(row.pairing_expires_at.as_deref());
            if let Some((expected, expires_at)) = valid_code {
                let not_expired = DateTime::parse_from_rfc3339(expires_at)
                    .map(|dt| dt.with_timezone(&Utc) > Utc::now())
                    .unwrap_or(false);
                if not_expired && constant_time_eq_ci(code, expected) {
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
                            &format!("Connected to {bot_label} on RushDino. Send a message anytime."),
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

        // Fail closed: ignore any chat other than the paired private DM.
        if row.allowed_chat_id != Some(chat_id) {
            return Ok(());
        }

        if check_body_size(text.len()).is_err()
            || scan_prompt_injection(text).taint >= TaintLevel::Malicious
        {
            let _ = self
                .send_text_chunks(token, chat_id, "Message rejected by RushDino safety filter.")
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

    async fn get_me(&self, token: &str) -> Result<TelegramBotIdentity> {
        let base = self.api_base.read().await.clone();
        let url = format!("{base}/bot{token}/getMe");
        let response = self.client.get(url).send().await.map_err(|_| {
            AppError::Provider(
                "Telegram API request failed. Check network access and try again.".into(),
            )
        })?;
        parse_telegram_response(response).await
    }

    async fn get_updates(
        &self,
        token: &str,
        offset: i64,
        timeout_secs: u64,
    ) -> Result<Vec<TelegramUpdate>> {
        let base = self.api_base.read().await.clone();
        let url = format!("{base}/bot{token}/getUpdates");
        let mut body = serde_json::json!({
            "timeout": timeout_secs,
            "allowed_updates": ["message"],
        });
        if offset > 0 {
            body["offset"] = serde_json::json!(offset);
        }
        let response = self
            .client
            .post(url)
            .json(&body)
            .send()
            .await
            .map_err(|_| {
                AppError::Provider(
                    "Telegram API request failed. Check network access and try again.".into(),
                )
            })?;
        parse_telegram_response(response).await
    }

    async fn send_text_chunks(&self, token: &str, chat_id: i64, text: &str) -> Result<()> {
        for chunk in chunk_telegram_text(text, TELEGRAM_MAX_MESSAGE_CHARS) {
            self.send_message(token, chat_id, &chunk).await?;
        }
        Ok(())
    }

    async fn send_message(&self, token: &str, chat_id: i64, text: &str) -> Result<()> {
        let base = self.api_base.read().await.clone();
        let url = format!("{base}/bot{token}/sendMessage");
        let response = self
            .client
            .post(url)
            .json(&serde_json::json!({
                "chat_id": chat_id,
                "text": text,
            }))
            .send()
            .await
            .map_err(|_| {
                AppError::Provider(
                    "Telegram API request failed. Check network access and try again.".into(),
                )
            })?;
        let _: serde_json::Value = parse_telegram_response(response).await?;
        Ok(())
    }
}

async fn parse_telegram_response<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
) -> Result<T> {
    let status = response.status();
    if status == reqwest::StatusCode::UNAUTHORIZED {
        return Err(AppError::Validation(
            "Telegram rejected the bot token. Check or replace the token.".into(),
        ));
    }
    if status == reqwest::StatusCode::CONFLICT {
        return Err(AppError::Conflict(
            "Another client is already polling this Telegram bot.".into(),
        ));
    }
    let body = response
        .json::<TelegramApiResponse<T>>()
        .await
        .map_err(|_| AppError::Provider("Telegram returned an invalid response.".into()))?;
    if !body.ok {
        return Err(match body.error_code {
            Some(401) => AppError::Validation(
                "Telegram rejected the bot token. Check or replace the token.".into(),
            ),
            Some(409) => {
                AppError::Conflict("Another client is already polling this Telegram bot.".into())
            }
            Some(code) => AppError::Provider(format!("Telegram API returned error {code}.")),
            None => AppError::Provider(format!(
                "Telegram API returned HTTP {}.",
                status.as_u16()
            )),
        });
    }
    body.result
        .ok_or_else(|| AppError::Provider("Telegram API response had no result.".into()))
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

async fn ensure_bot_exists(pool: &SqlitePool, agent_id: &str) -> Result<()> {
    if agent_id.trim().is_empty()
        || agent_id.starts_with('.')
        || agent_id.contains('/')
        || agent_id.contains('\\')
    {
        return Err(AppError::Validation("invalid agent id".into()));
    }
    let exists: Option<i64> = sqlx::query_scalar("SELECT 1 FROM bots WHERE id = ?1")
        .bind(agent_id)
        .fetch_optional(pool)
        .await?;
    if exists.is_none() {
        return Err(AppError::NotFound(format!("bot '{agent_id}' not found")));
    }
    Ok(())
}

async fn fetch_connection_row(
    pool: &SqlitePool,
    agent_id: &str,
) -> Result<Option<StoredConnectionRow>> {
    let row = sqlx::query(
        "SELECT enabled, bot_username, bot_display_name, allowed_chat_id,
                allowed_username, pairing_code, pairing_expires_at,
                last_update_id, state, last_error, last_connected_at
         FROM bot_telegram_connections
         WHERE agent_id = ?1",
    )
    .bind(agent_id)
    .fetch_optional(pool)
    .await?;

    Ok(row.map(|row| StoredConnectionRow {
        enabled: row.get::<i64, _>("enabled") != 0,
        bot_username: row.get("bot_username"),
        bot_display_name: row.get("bot_display_name"),
        allowed_chat_id: row.get("allowed_chat_id"),
        allowed_username: row.get("allowed_username"),
        pairing_code: row.get("pairing_code"),
        pairing_expires_at: row.get("pairing_expires_at"),
        last_update_id: row.get("last_update_id"),
        state: row.get("state"),
        last_error: row.get("last_error"),
        last_connected_at: row.get("last_connected_at"),
    }))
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

fn build_status(
    agent_id: &str,
    row: Option<&StoredConnectionRow>,
    token_configured: bool,
) -> BotTelegramStatus {
    let Some(row) = row else {
        return BotTelegramStatus {
            agent_id: agent_id.to_owned(),
            connected: false,
            state: "disconnected".to_owned(),
            bot_username: None,
            bot_display_name: None,
            paired: false,
            allowed_chat_id: None,
            allowed_username: None,
            pairing_code: None,
            pairing_expires_at: None,
            last_error: None,
            last_connected_at: None,
            token_configured,
        };
    };

    let paired = row.allowed_chat_id.is_some();
    let unexpired_pairing = if !paired {
        row.pairing_code
            .as_ref()
            .zip(row.pairing_expires_at.as_ref())
            .filter(|(_, expires_at)| {
                DateTime::parse_from_rfc3339(expires_at)
                    .map(|dt| dt.with_timezone(&Utc) > Utc::now())
                    .unwrap_or(false)
            })
            .map(|(code, expires)| (code.clone(), expires.clone()))
    } else {
        None
    };

    BotTelegramStatus {
        agent_id: agent_id.to_owned(),
        connected: token_configured && row.enabled,
        state: if token_configured {
            row.state.clone()
        } else {
            "disconnected".to_owned()
        },
        bot_username: row.bot_username.clone(),
        bot_display_name: row.bot_display_name.clone(),
        paired,
        allowed_chat_id: row.allowed_chat_id,
        allowed_username: row.allowed_username.clone(),
        pairing_code: unexpired_pairing.as_ref().map(|(code, _)| code.clone()),
        pairing_expires_at: unexpired_pairing.map(|(_, expires)| expires),
        last_error: row.last_error.clone(),
        last_connected_at: row.last_connected_at.clone(),
        token_configured,
    }
}

fn load_bot_token(credentials_path: &std::path::Path, agent_id: &str) -> Result<Option<String>> {
    let credentials = CredentialsConfig::load_from_path(credentials_path)?;
    Ok(credentials
        .telegram_bot_tokens
        .get(agent_id)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty()))
}

async fn save_bot_token(state: &AppState, agent_id: &str, token: &str) -> Result<bool> {
    let _config_guard = state.runtime.config_write_lock.lock().await;
    let _file_guard = state.runtime.lock_config_file().await?;
    let mut credentials = CredentialsConfig::load_from_path(&state.credentials_path)?;
    let changed = credentials
        .telegram_bot_tokens
        .get(agent_id)
        .map(|existing| existing.trim() != token)
        .unwrap_or(true);
    credentials
        .telegram_bot_tokens
        .insert(agent_id.to_owned(), token.to_owned());
    credentials.save_to_path(&state.credentials_path)?;
    Ok(changed)
}

async fn remove_bot_token(state: &AppState, agent_id: &str) -> Result<()> {
    let _config_guard = state.runtime.config_write_lock.lock().await;
    let _file_guard = state.runtime.lock_config_file().await?;
    let mut credentials = CredentialsConfig::load_from_path(&state.credentials_path)?;
    if credentials.telegram_bot_tokens.remove(agent_id).is_some() {
        credentials.save_to_path(&state.credentials_path)?;
    }
    Ok(())
}

pub(crate) fn validate_token_format(raw: &str) -> Result<String> {
    let token = raw.trim();
    if token.len() < 10
        || token.len() > 256
        || !token.contains(':')
        || !token.chars().all(|c| c.is_ascii_graphic())
    {
        return Err(AppError::Validation(
            "Enter a valid Telegram bot token from @BotFather.".into(),
        ));
    }
    Ok(token.to_owned())
}

pub(crate) fn generate_pairing_code() -> String {
    let uuid = Uuid::new_v4();
    let bytes = uuid.as_bytes();
    let mut out = String::with_capacity(6);
    for idx in 0..6 {
        let ch = PAIRING_ALPHABET[(bytes[idx] & 0x1F) as usize] as char;
        out.push(ch);
    }
    out
}

pub(crate) fn constant_time_eq_ci(provided: &str, expected: &str) -> bool {
    let a = provided.trim().to_ascii_uppercase();
    let b = expected.trim().to_ascii_uppercase();
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.bytes().zip(b.bytes()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub(crate) fn parse_pairing_code(text: &str) -> Option<&str> {
    let mut parts = text.split_whitespace();
    let command = parts.next()?;
    let cmd_base = command.split('@').next().unwrap_or(command);
    if !matches!(cmd_base, "/pair" | "/start") {
        return None;
    }
    let code = parts.next()?.trim();
    if code.is_empty() || parts.next().is_some() {
        return None;
    }
    Some(code)
}

fn is_bare_start_command(text: &str) -> bool {
    let mut parts = text.split_whitespace();
    let Some(command) = parts.next() else {
        return false;
    };
    let cmd_base = command.split('@').next().unwrap_or(command);
    cmd_base == "/start" && parts.next().is_none()
}

pub(crate) fn chunk_telegram_text(text: &str, max_chars: usize) -> Vec<String> {
    if text.is_empty() || max_chars == 0 {
        return vec![text.to_owned()];
    }
    let mut chunks = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        if rest.chars().count() <= max_chars {
            chunks.push(rest.to_owned());
            break;
        }
        let hard_split = rest
            .char_indices()
            .nth(max_chars)
            .map(|(idx, _)| idx)
            .unwrap_or(rest.len());
        let window = &rest[..hard_split];
        let split_at = window
            .rfind('\n')
            .filter(|pos| *pos > 0)
            .or_else(|| window.rfind(' ').filter(|pos| *pos > 0))
            .unwrap_or(hard_split);
        let piece = rest[..split_at].trim_end();
        if !piece.is_empty() {
            chunks.push(piece.to_owned());
        }
        rest = rest[split_at..].trim_start();
    }
    chunks
}

#[cfg(test)]
#[path = "telegram_tests.rs"]
mod tests;
