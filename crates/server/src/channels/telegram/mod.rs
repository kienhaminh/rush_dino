//! Per-bot Telegram Bot API connection, one-time DM pairing, and background long-polling.

pub(crate) mod cards;
mod client;
mod inbound;
mod interactive_delivery;
mod media;
pub(crate) mod media_cache;
mod media_types;
mod output;
pub(crate) use media_types::{TelegramMedia, TelegramMediaKind, TelegramMediaSource};
mod pairing;
mod polling;
mod profile;
mod readable_text;
mod reconcile;
mod table_text;
mod typing;

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{atomic::Ordering, Arc},
    time::Duration,
};

use async_trait::async_trait;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use tokio::{
    sync::{Mutex, RwLock},
    task::JoinHandle,
};

use rushdino_common::{AppError, CredentialsConfig, Result};

use crate::{
    channels::{ChannelPlatform, DeliveryError},
    state::AppState,
};

use client::TELEGRAM_API_DEFAULT_BASE;
pub(crate) use client::TELEGRAM_MAX_MESSAGE_CHARS;
use pairing::{generate_pairing_code, is_unexpired, validate_token_format, PAIRING_TTL_MINUTES};

#[cfg(test)]
use client::chunk_telegram_text;
#[cfg(test)]
use pairing::{constant_time_eq_ci, parse_pairing_code};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BotTelegramStatus {
    pub bot_id: String,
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
    enabled: std::sync::atomic::AtomicBool,
    credentials_path: PathBuf,
    redactor: Arc<rushdino_security::SecretRedactor>,
    tokens: std::sync::RwLock<Option<HashMap<String, String>>>,
    pub(super) client: reqwest::Client,
    pub(super) api_base: Arc<RwLock<String>>,
    pub(super) workers: Mutex<HashMap<String, JoinHandle<()>>>,
    pub(super) poll_locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
}

impl TelegramManager {
    pub(crate) fn new(
        credentials_path: PathBuf,
        redactor: Arc<rushdino_security::SecretRedactor>,
    ) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(35))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            enabled: std::sync::atomic::AtomicBool::new(true),
            credentials_path,
            redactor,
            tokens: std::sync::RwLock::new(None),
            client,
            api_base: Arc::new(RwLock::new(TELEGRAM_API_DEFAULT_BASE.to_owned())),
            workers: Mutex::new(HashMap::new()),
            poll_locks: Mutex::new(HashMap::new()),
        }
    }

    pub(crate) fn reload_tokens(&self, credentials: &CredentialsConfig) {
        *self.tokens.write().unwrap_or_else(|e| e.into_inner()) =
            Some(credentials.telegram_bot_tokens.clone());
    }

    pub(crate) async fn set_plugin_enabled(&self, state: &AppState, enabled: bool) -> Result<()> {
        if self
            .enabled
            .swap(enabled, std::sync::atomic::Ordering::AcqRel)
            != enabled
        {
            if enabled {
                if state
                    .runtime
                    .engine_background_enabled
                    .load(std::sync::atomic::Ordering::Acquire)
                {
                    self.start_all_workers(state).await?;
                }
            } else {
                self.shutdown().await;
            }
        }
        Ok(())
    }

    pub(crate) fn require_enabled(&self) -> Result<()> {
        if !self.enabled.load(std::sync::atomic::Ordering::Acquire) {
            return Err(rushdino_common::AppError::Validation(
                "Telegram plugin is disabled".into(),
            ));
        }
        Ok(())
    }

    pub(crate) fn get_bot_token(&self, bot_id: &str) -> Result<Option<String>> {
        self.require_enabled()?;
        if let Some(map) = self
            .tokens
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            return Ok(normalize_token(map.get(bot_id)));
        }
        let credentials = CredentialsConfig::load_from_path(&self.credentials_path)?;
        let token = normalize_token(credentials.telegram_bot_tokens.get(bot_id));
        let mut cache = self.tokens.write().unwrap_or_else(|e| e.into_inner());
        if cache.is_none() {
            *cache = Some(credentials.telegram_bot_tokens);
        } else if let Some(map) = cache.as_ref() {
            return Ok(normalize_token(map.get(bot_id)));
        }
        Ok(token)
    }

    fn set_cached_token(&self, bot_id: &str, token: String) {
        let mut cache = self.tokens.write().unwrap_or_else(|e| e.into_inner());
        if let Some(map) = cache.as_mut() {
            map.insert(bot_id.to_owned(), token);
        }
    }

    fn remove_cached_token(&self, bot_id: &str) {
        let mut cache = self.tokens.write().unwrap_or_else(|e| e.into_inner());
        if let Some(map) = cache.as_mut() {
            map.remove(bot_id);
        }
    }

    #[cfg(feature = "test-support")]
    pub async fn set_api_base_for_tests(&self, base: &str) {
        *self.api_base.write().await = base.trim_end_matches('/').to_owned();
    }

    pub async fn get_connection(
        &self,
        state: &AppState,
        agent_id: &str,
    ) -> Result<BotTelegramStatus> {
        ensure_bot_exists(state.pool().as_ref(), agent_id).await?;
        let token_configured = self.get_bot_token(agent_id)?.is_some();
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
            _ => self.get_bot_token(agent_id)?.ok_or_else(|| {
                AppError::Validation("Enter a Telegram bot token from @BotFather.".into())
            })?,
        };

        let identity = self.get_me(&token).await?;
        let token_changed = save_bot_token(state, agent_id, &token).await?;
        self.set_cached_token(agent_id, token.clone());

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
            self.spawn_worker(state, agent_id.to_owned()).await;
        }
        self.get_connection(state, agent_id).await
    }

    pub async fn regenerate_pairing(
        &self,
        state: &AppState,
        agent_id: &str,
    ) -> Result<BotTelegramStatus> {
        ensure_bot_exists(state.pool().as_ref(), agent_id).await?;
        if self.get_bot_token(agent_id)?.is_none() {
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
            self.spawn_worker(state, agent_id.to_owned()).await;
        }
        self.get_connection(state, agent_id).await
    }

    pub async fn disconnect(&self, state: &AppState, agent_id: &str) -> Result<BotTelegramStatus> {
        ensure_bot_exists(state.pool().as_ref(), agent_id).await?;
        self.cleanup_deleted_bot(state, agent_id).await?;
        Ok(build_status(agent_id, None, false))
    }

    pub async fn cleanup_deleted_bot(&self, state: &AppState, agent_id: &str) -> Result<()> {
        self.cleanup_bot_parts(state.pool().as_ref(), state.config_store(), agent_id)
            .await?;
        let credentials = state.config_store().load_credentials()?;
        state.runtime.update_redactor(&credentials);
        Ok(())
    }

    async fn cleanup_bot_parts(
        &self,
        pool: &sqlx::SqlitePool,
        config: &crate::config_store::ConfigStore,
        agent_id: &str,
    ) -> Result<()> {
        if let Some(handle) = self.workers.lock().await.remove(agent_id) {
            handle.abort();
        }
        self.poll_locks.lock().await.remove(agent_id);
        let guard = config.lock_write().await?;
        let mut credentials = guard.load_credentials()?;
        if credentials.telegram_bot_tokens.remove(agent_id).is_some() {
            guard.save_credentials(&credentials)?;
        }
        drop(guard);
        self.remove_cached_token(agent_id);
        sqlx::query("DELETE FROM bot_telegram_connections WHERE agent_id = ?1")
            .bind(agent_id)
            .execute(pool)
            .await?;
        Ok(())
    }

    pub async fn start_all_workers(&self, state: &AppState) -> Result<()> {
        if !crate::workspace_services::enabled_plugin_ids(&state.pool())
            .await?
            .iter()
            .any(|id| id == "telegram")
        {
            self.enabled
                .store(false, std::sync::atomic::Ordering::Release);
            return Ok(());
        }
        self.enabled
            .store(true, std::sync::atomic::Ordering::Release);
        let credentials = state.config_store().load_credentials()?;
        self.reload_tokens(&credentials);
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
                self.spawn_worker(state, agent_id).await;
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
}

#[async_trait]
impl ChannelPlatform for TelegramManager {
    async fn cleanup_deleted_bot(
        &self,
        pool: &sqlx::SqlitePool,
        config: &crate::config_store::ConfigStore,
        agent_id: &str,
    ) -> Result<()> {
        self.cleanup_bot_parts(pool, config, agent_id).await
    }
    async fn update_profile(
        &self,
        bot_id: &str,
        change: crate::channels::ProfileChange,
    ) -> Result<()> {
        self.update_telegram_profile(bot_id, change).await
    }

    fn id(&self) -> &'static str {
        "telegram"
    }

    fn max_message_len(&self) -> usize {
        TELEGRAM_MAX_MESSAGE_CHARS
    }

    fn format_hint(&self) -> String {
        format!(
            "Telegram. Text is plain and longer answers split at {} characters.",
            self.max_message_len()
        )
    }

    async fn deliver(
        &self,
        bot_id: &str,
        chat_id: &str,
        thread_id: &str,
        reply_to: Option<&str>,
        text: &str,
    ) -> std::result::Result<Option<String>, DeliveryError> {
        let token = self
            .get_bot_token(bot_id)
            .map_err(|err| DeliveryError::Permanent(err.to_string()))?
            .ok_or_else(|| {
                DeliveryError::Permanent(format!("bot '{bot_id}' has no Telegram account"))
            })?;
        let chat_id = chat_id
            .parse::<i64>()
            .map_err(|_| DeliveryError::Permanent("invalid Telegram chat id".to_owned()))?;
        let target = client::TelegramTarget {
            chat_id,
            thread_id: thread_id.parse::<i64>().ok(),
            reply_to: reply_to.and_then(|id| id.parse::<i64>().ok()),
        };
        self.send_to_classified(&token, target, text)
            .await
            .map(|id| id.map(|value| value.to_string()))
    }

    async fn send_interactive(
        &self,
        bot_id: &str,
        expected_account: u64,
        chat_id: &str,
        thread_id: &str,
        reply_to: Option<&str>,
        text: &str,
    ) -> std::result::Result<String, DeliveryError> {
        self.send_interactive_text(bot_id, expected_account, chat_id, thread_id, reply_to, text)
            .await
    }

    async fn edit_text(
        &self,
        bot_id: &str,
        expected_account: u64,
        chat_id: &str,
        message_id: &str,
        text: &str,
    ) -> std::result::Result<(), DeliveryError> {
        self.edit_interactive_text(bot_id, expected_account, chat_id, message_id, text)
            .await
    }

    async fn set_pin(
        &self,
        bot_id: &str,
        expected_account: u64,
        chat_id: &str,
        message_id: &str,
        pin: bool,
    ) -> std::result::Result<(), DeliveryError> {
        self.set_interactive_pin(bot_id, expected_account, chat_id, message_id, pin)
            .await
    }

    async fn send_poll(
        &self,
        bot_id: &str,
        expected_account: u64,
        chat_id: &str,
        thread_id: &str,
        question: &str,
        options: &[String],
    ) -> std::result::Result<String, DeliveryError> {
        self.send_interactive_poll(
            bot_id,
            expected_account,
            chat_id,
            thread_id,
            question,
            options,
        )
        .await
    }

    async fn deliver_media(
        &self,
        bot_id: &str,
        chat_id: &str,
        thread_id: &str,
        reply_to: Option<&str>,
        media: TelegramMedia,
        caption: &str,
    ) -> std::result::Result<Option<String>, DeliveryError> {
        let token = self
            .get_bot_token(bot_id)
            .map_err(|_| {
                DeliveryError::Permanent("could not load Telegram credentials".to_owned())
            })?
            .ok_or_else(|| {
                DeliveryError::Permanent(format!("bot '{bot_id}' has no Telegram account"))
            })?;
        let chat_id = chat_id
            .parse::<i64>()
            .ok()
            .filter(|id| *id != 0)
            .ok_or_else(|| DeliveryError::Permanent("invalid Telegram chat id".to_owned()))?;
        let target = client::TelegramTarget {
            chat_id,
            thread_id: thread_id.parse::<i64>().ok(),
            reply_to: reply_to.and_then(|id| id.parse::<i64>().ok()),
        };
        self.send_media(&token, target, media, caption)
            .await
            .map(|id| Some(id.to_string()))
    }

    #[allow(clippy::too_many_arguments)]
    async fn deliver_card(
        &self,
        bot_id: &str,
        expected_account: u64,
        chat_id: &str,
        thread_id: &str,
        reply_to: Option<&str>,
        text: &str,
        media: Option<TelegramMedia>,
        markup: &serde_json::Value,
    ) -> std::result::Result<Option<String>, DeliveryError> {
        self.check_outgoing_text(text)?;
        self.check_outgoing_text(&markup.to_string())?;
        if !markup.is_object() {
            return Err(DeliveryError::Permanent(
                "invalid Telegram reply markup".into(),
            ));
        }
        let limit = if media.is_some() {
            1024
        } else {
            TELEGRAM_MAX_MESSAGE_CHARS
        };
        if text.chars().count() > limit || (media.is_none() && text.trim().is_empty()) {
            return Err(DeliveryError::Permanent(
                "invalid Telegram card text length".into(),
            ));
        }
        if media
            .as_ref()
            .is_some_and(|item| !item.kind.supports_caption() && !text.is_empty())
        {
            return Err(DeliveryError::Permanent(
                "this Telegram media does not support a caption".into(),
            ));
        }
        let token = self
            .get_bot_token(bot_id)
            .map_err(|_| DeliveryError::Permanent("could not load Telegram credentials".into()))?
            .ok_or_else(|| {
                DeliveryError::Permanent(format!("bot '{bot_id}' has no Telegram account"))
            })?;
        let token_account = token
            .split_once(':')
            .and_then(|(id, _)| id.parse::<u64>().ok());
        if token_account != Some(expected_account) {
            return Err(DeliveryError::Permanent(
                "the Telegram account changed before card delivery".into(),
            ));
        }
        let chat_id = chat_id
            .parse::<i64>()
            .ok()
            .filter(|id| *id != 0)
            .ok_or_else(|| DeliveryError::Permanent("invalid Telegram chat id".into()))?;
        let target = client::TelegramTarget {
            chat_id,
            thread_id: thread_id.parse::<i64>().ok(),
            reply_to: reply_to.and_then(|id| id.parse::<i64>().ok()),
        };
        let id = match media {
            Some(media) => {
                self.send_media_with_markup(&token, target, media, text, Some(markup))
                    .await?
            }
            None => {
                self.send_message(&token, target, target.reply_to, text, Some(markup))
                    .await?
            }
        };
        if id <= 0 {
            return Err(DeliveryError::Permanent(
                "Telegram card response had no valid message id.".into(),
            ));
        }
        Ok(Some(id.to_string()))
    }

    fn telegram_account_id(&self, bot_id: &str) -> Option<u64> {
        let token = self.get_bot_token(bot_id).ok()??;
        token
            .split_once(':')?
            .0
            .parse::<u64>()
            .ok()
            .filter(|id| *id > 0)
    }

    async fn set_message_reaction(
        &self,
        bot_id: &str,
        chat_id: &str,
        message_id: &str,
        emoji: &str,
    ) -> std::result::Result<(), DeliveryError> {
        let chat_id = chat_id
            .parse::<i64>()
            .ok()
            .filter(|id| *id != 0)
            .ok_or_else(|| DeliveryError::Permanent("invalid Telegram chat id".to_owned()))?;
        let message_id = message_id
            .parse::<i64>()
            .ok()
            .filter(|id| *id > 0)
            .ok_or_else(|| DeliveryError::Permanent("invalid Telegram message id".to_owned()))?;
        let token = self
            .get_bot_token(bot_id)
            .map_err(|_| {
                DeliveryError::Permanent("could not load Telegram credentials".to_owned())
            })?
            .ok_or_else(|| {
                DeliveryError::Permanent(format!("bot '{bot_id}' has no Telegram account"))
            })?;
        self.set_reaction(&token, chat_id, message_id, emoji).await
    }

    async fn resolve_bot_usernames(
        &self,
        pool: &SqlitePool,
        bot_ids: &[String],
    ) -> Result<HashMap<String, String>> {
        if bot_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let wanted: HashSet<&str> = bot_ids.iter().map(String::as_str).collect();
        let rows = sqlx::query(
            "SELECT agent_id, bot_username FROM bot_telegram_connections WHERE bot_username IS NOT NULL",
        )
        .fetch_all(pool)
        .await?;
        let mut map = HashMap::new();
        for row in rows {
            let bot_id: String = row.try_get("agent_id")?;
            if wanted.contains(bot_id.as_str()) {
                if let Some(username) = row.try_get::<Option<String>, _>("bot_username")? {
                    map.insert(bot_id, username);
                }
            }
        }
        Ok(map)
    }

    async fn is_operator(&self, pool: &SqlitePool, platform_user_id: &str) -> Result<bool> {
        let Ok(user_id) = platform_user_id.parse::<i64>() else {
            return Ok(false);
        };
        Ok(sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM bot_telegram_connections WHERE allowed_chat_id = ?1)",
        )
        .bind(user_id)
        .fetch_one(pool)
        .await?)
    }

    async fn operator_user_ids(&self, pool: &SqlitePool) -> Result<HashSet<String>> {
        let rows: Vec<i64> = sqlx::query_scalar(
            "SELECT DISTINCT allowed_chat_id FROM bot_telegram_connections WHERE allowed_chat_id IS NOT NULL",
        )
        .fetch_all(pool)
        .await?;
        Ok(rows.into_iter().map(|id| id.to_string()).collect())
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
            bot_id: agent_id.to_owned(),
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
        bot_id: agent_id.to_owned(),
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

fn normalize_token(raw: Option<&String>) -> Option<String> {
    raw.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

async fn save_bot_token(state: &AppState, agent_id: &str, token: &str) -> Result<bool> {
    let guard = state.config_store().lock_write().await?;
    let mut credentials = guard.load_credentials()?;
    let changed = credentials
        .telegram_bot_tokens
        .get(agent_id)
        .map(|existing| existing.trim() != token)
        .unwrap_or(true);
    credentials
        .telegram_bot_tokens
        .insert(agent_id.to_owned(), token.to_owned());
    guard.save_credentials(&credentials)?;
    state.runtime.update_redactor(&credentials);
    drop(guard);
    Ok(changed)
}

#[cfg(test)]
#[path = "telegram_tests.rs"]
mod tests;
