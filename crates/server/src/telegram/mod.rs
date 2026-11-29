//! Per-bot Telegram Bot API connection, one-time DM pairing, and background long-polling.

mod client;
mod pairing;
mod polling;

use std::{
    collections::HashMap,
    sync::{atomic::Ordering, Arc},
    time::Duration,
};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use tokio::{
    sync::{Mutex, RwLock},
    task::JoinHandle,
};

use rushdino_common::{AppError, CredentialsConfig, Result};

use crate::state::AppState;

use client::TELEGRAM_API_DEFAULT_BASE;
pub use client::{TelegramChat, TelegramMessage, TelegramUpdate, TelegramUser};
use pairing::{generate_pairing_code, is_unexpired, validate_token_format, PAIRING_TTL_MINUTES};

#[cfg(test)]
use client::chunk_telegram_text;
#[cfg(test)]
use pairing::{constant_time_eq_ci, parse_pairing_code};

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

pub(super) struct StoredConnectionRow {
    pub(super) enabled: bool,
    pub(super) bot_username: Option<String>,
    pub(super) bot_display_name: Option<String>,
    pub(super) allowed_chat_id: Option<i64>,
    pub(super) allowed_username: Option<String>,
    pub(super) pairing_code: Option<String>,
    pub(super) pairing_expires_at: Option<String>,
    pub(super) last_update_id: i64,
    pub(super) state: String,
    pub(super) last_error: Option<String>,
    pub(super) last_connected_at: Option<String>,
}

pub struct TelegramManager {
    pub(super) client: reqwest::Client,
    pub(super) api_base: Arc<RwLock<String>>,
    pub(super) workers: Mutex<HashMap<String, JoinHandle<()>>>,
    pub(super) poll_locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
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
            _ => load_bot_token(&state.credentials_path, agent_id)?.ok_or_else(|| {
                AppError::Validation("Enter a Telegram bot token from @BotFather.".into())
            })?,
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
        let (
            allowed_chat_id,
            allowed_username,
            pairing_code,
            pairing_expires_at,
            conn_state,
            last_update_id,
        ) = if keep_pairing {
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

        if state
            .runtime
            .engine_background_enabled
            .load(Ordering::Acquire)
        {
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

        if state
            .runtime
            .engine_background_enabled
            .load(Ordering::Acquire)
        {
            self.spawn_worker(state.clone(), agent_id.to_owned()).await;
        }
        self.get_connection(state, agent_id).await
    }

    pub async fn disconnect(&self, state: &AppState, agent_id: &str) -> Result<BotTelegramStatus> {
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

    /// Sends `text` into a chat with `bot_id`'s own account; returns the first message id.
    pub(crate) async fn deliver(
        &self,
        state: &AppState,
        bot_id: &str,
        chat_id: &str,
        thread_id: &str,
        reply_to: Option<&str>,
        text: &str,
    ) -> Result<Option<i64>> {
        let token = load_bot_token(&state.credentials_path, bot_id)?.ok_or_else(|| {
            AppError::Validation(format!("bot '{bot_id}' has no Telegram account"))
        })?;
        let chat_id = chat_id
            .parse::<i64>()
            .map_err(|_| AppError::Validation("invalid Telegram chat id".into()))?;
        let target = client::TelegramTarget {
            chat_id,
            thread_id: thread_id.parse::<i64>().ok(),
            reply_to: reply_to.and_then(|id| id.parse::<i64>().ok()),
        };
        self.send_to(&token, target, text).await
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

pub(super) async fn fetch_connection_row(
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
            .filter(|(_, expires_at)| is_unexpired(expires_at))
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

pub(super) fn load_bot_token(
    credentials_path: &std::path::Path,
    agent_id: &str,
) -> Result<Option<String>> {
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

#[cfg(test)]
#[path = "telegram_tests.rs"]
mod tests;
