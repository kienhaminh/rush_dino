mod client;
mod delivery;
mod dispatch;
mod feedback;
mod input_replies;
pub(crate) mod metrics;
pub(crate) mod mtproto;
mod mtproto_session;
pub(crate) mod notifications;
pub(crate) mod pairing;
mod pairing_storage;
mod runs;
mod storage;

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{extract::State, Json};
use rushdino_common::{config::validate_telegram_bot_token, AppConfig, CredentialsConfig, Result};
use rushdino_security::validation::check_body_size;
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;

use crate::{input_request_gate::InputRequestGate, runtime_state::RuntimeState, state::AppState};

use self::client::{ApiFailure, BotIdentity, TelegramClient, TelegramUpdate};
use self::input_replies::{InputWait, WaitKey};

const POLL_RETRY_DELAY: Duration = Duration::from_secs(1);
const WORKER_IDLE_DELAY: Duration = Duration::from_millis(500);

#[derive(Clone)]
struct TelegramGateway {
    pool: Arc<SqlitePool>,
    runtime: Arc<RuntimeState>,
    input_gate: Arc<InputRequestGate>,
    config_path: PathBuf,
    credentials_path: PathBuf,
    active_updates: Arc<Mutex<HashSet<(i64, i64)>>>,
    active_group_topics: Arc<Mutex<HashSet<(i64, i64, i64)>>>,
    input_waits: Arc<Mutex<HashMap<WaitKey, InputWait>>>,
    feedback_retry_at: Arc<Mutex<Option<tokio::time::Instant>>>,
    mtproto: Arc<tokio::sync::Mutex<Option<mtproto::Connection>>>,
}

enum Admission {
    Allowed,
    Revoked,
    Paused,
}

#[derive(Serialize)]
pub struct TelegramStatusResponse {
    enabled: bool,
    state: String,
    bot_username: Option<String>,
    last_error: Option<String>,
}

pub fn spawn(
    pool: Arc<SqlitePool>,
    runtime: Arc<RuntimeState>,
    input_gate: Arc<InputRequestGate>,
    config_path: PathBuf,
    credentials_path: PathBuf,
) {
    let gateway = Arc::new(TelegramGateway {
        pool,
        runtime,
        input_gate,
        config_path,
        credentials_path,
        active_updates: Arc::new(Mutex::new(HashSet::new())),
        active_group_topics: Arc::new(Mutex::new(HashSet::new())),
        input_waits: Arc::new(Mutex::new(HashMap::new())),
        feedback_retry_at: Arc::new(Mutex::new(Some(tokio::time::Instant::now()))),
        mtproto: Arc::new(tokio::sync::Mutex::new(None)),
    });
    tokio::spawn(gateway.clone().poll_loop());
    tokio::spawn(gateway.clone().outbox_loop());
}

pub async fn status(State(state): State<AppState>) -> Result<Json<TelegramStatusResponse>> {
    let config = AppConfig::load_from_path(&state.config_path)?;
    if !config.telegram.enabled {
        return Ok(Json(TelegramStatusResponse {
            enabled: false,
            state: "disabled".to_owned(),
            bot_username: None,
            last_error: None,
        }));
    }
    if let Err(error) = config.telegram.validate() {
        return Ok(Json(TelegramStatusResponse {
            enabled: true,
            state: "error".to_owned(),
            bot_username: None,
            last_error: Some(error.to_string()),
        }));
    }
    let credentials = match CredentialsConfig::load_from_path(&state.credentials_path) {
        Ok(credentials) => credentials.with_env_fallbacks(),
        Err(_) => {
            return Ok(Json(TelegramStatusResponse {
                enabled: true,
                state: "error".to_owned(),
                bot_username: None,
                last_error: Some("Telegram credentials could not be loaded.".to_owned()),
            }));
        }
    };
    let Some(token) = credentials
        .telegram_bot_token
        .as_deref()
        .filter(|token| !token.trim().is_empty())
    else {
        return Ok(Json(TelegramStatusResponse {
            enabled: true,
            state: "error".to_owned(),
            bot_username: None,
            last_error: Some("Telegram bot token is not configured.".to_owned()),
        }));
    };
    if validate_telegram_bot_token(token).is_err() {
        return Ok(Json(TelegramStatusResponse {
            enabled: true,
            state: "error".to_owned(),
            bot_username: None,
            last_error: Some("Telegram bot token has an invalid format.".to_owned()),
        }));
    }

    let fingerprint = connection_fingerprint(token, &config.telegram.api_base_url);
    let current = storage::get_runtime_status(state.pool().as_ref()).await?;
    let fingerprint_matches = current.token_fingerprint.as_deref() == Some(fingerprint.as_str());
    let state = if fingerprint_matches {
        current.state
    } else {
        "connecting".to_owned()
    };
    Ok(Json(TelegramStatusResponse {
        enabled: true,
        state,
        bot_username: fingerprint_matches
            .then_some(current.bot_username)
            .flatten(),
        last_error: fingerprint_matches.then_some(current.last_error).flatten(),
    }))
}

impl TelegramGateway {
    async fn poll_loop(self: Arc<Self>) {
        let mut identity: Option<(String, String, BotIdentity)> = None;
        loop {
            let (config, credentials) = match self.load_settings() {
                Ok(settings) => settings,
                Err(category) => {
                    identity = None;
                    self.set_status_error(category, None, None).await;
                    tokio::time::sleep(POLL_RETRY_DELAY).await;
                    continue;
                }
            };
            if !config.telegram.enabled {
                identity = None;
                if let Err(error) =
                    storage::set_status(self.pool.as_ref(), "disabled", None, None, None, None)
                        .await
                {
                    tracing::warn!(error = %error, "failed to update Telegram status");
                }
                tokio::time::sleep(POLL_RETRY_DELAY).await;
                continue;
            }

            let token = credentials
                .telegram_bot_token
                .as_deref()
                .unwrap_or_default();
            let fingerprint = connection_fingerprint(token, &config.telegram.api_base_url);
            if identity
                .as_ref()
                .is_none_or(|(seen_fingerprint, _, _)| seen_fingerprint != &fingerprint)
            {
                identity = None;
                if let Err(error) = storage::set_status(
                    self.pool.as_ref(),
                    "connecting",
                    None,
                    None,
                    Some(&fingerprint),
                    None,
                )
                .await
                {
                    tracing::warn!(error = %error, "failed to update Telegram status");
                }
                let api = match TelegramClient::new(&config.telegram.api_base_url, token) {
                    Ok(client) => client,
                    Err(error) => {
                        self.set_status_error(error.category, None, Some(&fingerprint))
                            .await;
                        sleep_after_api_failure(&error).await;
                        continue;
                    }
                };
                match api.get_me().await {
                    Ok(bot) => {
                        let username = bot.username.clone().unwrap_or_default();
                        if let Err(error) =
                            storage::upsert_bot_identity(self.pool.as_ref(), bot.id, &username)
                                .await
                        {
                            tracing::warn!(error = %error, "failed to store Telegram bot identity");
                            tokio::time::sleep(POLL_RETRY_DELAY).await;
                            continue;
                        }
                        if let Err(error) = storage::set_status(
                            self.pool.as_ref(),
                            "connected",
                            Some(bot.id),
                            bot.username.as_deref(),
                            Some(&fingerprint),
                            None,
                        )
                        .await
                        {
                            tracing::warn!(error = %error, "failed to update Telegram status");
                        }
                        identity = Some((
                            fingerprint.clone(),
                            config.telegram.api_base_url.clone(),
                            bot,
                        ));
                    }
                    Err(error) => {
                        self.set_status_error(error.category, None, Some(&fingerprint))
                            .await;
                        sleep_after_api_failure(&error).await;
                        continue;
                    }
                }
            }

            let Some((_, base_url, bot)) = identity.as_ref() else {
                tokio::time::sleep(POLL_RETRY_DELAY).await;
                continue;
            };
            let api = match TelegramClient::new(base_url, token) {
                Ok(client) => client,
                Err(error) => {
                    self.set_status_error(error.category, Some(bot.id), Some(&fingerprint))
                        .await;
                    sleep_after_api_failure(&error).await;
                    continue;
                }
            };
            let offset = match storage::next_update_offset(self.pool.as_ref(), bot.id).await {
                Ok(offset) => offset,
                Err(error) => {
                    tracing::warn!(error = %error, "failed to load Telegram polling offset");
                    tokio::time::sleep(POLL_RETRY_DELAY).await;
                    continue;
                }
            };
            match api.get_updates(offset).await {
                Ok(updates) => {
                    let (current_config, current_credentials) = match self.load_settings() {
                        Ok(settings) => settings,
                        Err(_) => continue,
                    };
                    if !current_config.telegram.enabled
                        || connection_fingerprint(
                            current_credentials
                                .telegram_bot_token
                                .as_deref()
                                .unwrap_or_default(),
                            &current_config.telegram.api_base_url,
                        ) != fingerprint
                    {
                        continue;
                    }
                    let current_status = match storage::get_runtime_status(self.pool.as_ref()).await
                    {
                        Ok(status) => status,
                        Err(error) => {
                            tracing::warn!(error = %error, "failed to verify Telegram poll identity");
                            continue;
                        }
                    };
                    if current_status.bot_id != Some(bot.id)
                        || current_status.token_fingerprint.as_deref() != Some(fingerprint.as_str())
                    {
                        continue;
                    }
                    let had_updates = !updates.is_empty();
                    for update in updates {
                        if let Err(error) = self
                            .ingest(
                                bot,
                                update,
                                &current_config.telegram.allowed_user_ids,
                                &current_config.telegram.allowed_group_ids,
                                &fingerprint,
                            )
                            .await
                        {
                            tracing::warn!(error = %error, "failed to persist Telegram update");
                            break;
                        }
                    }
                    if let Err(error) = storage::set_status(
                        self.pool.as_ref(),
                        "connected",
                        Some(bot.id),
                        bot.username.as_deref(),
                        Some(&fingerprint),
                        None,
                    )
                    .await
                    {
                        tracing::warn!(error = %error, "failed to update Telegram status");
                    }
                    if let Err(error) = self.process_inbox(bot.id).await {
                        tracing::warn!(error = %error, "failed to process Telegram inbox");
                    }
                    if !had_updates {
                        tokio::time::sleep(WORKER_IDLE_DELAY).await;
                    }
                }
                Err(error) => {
                    self.set_status_error(error.category, Some(bot.id), Some(&fingerprint))
                        .await;
                    sleep_after_api_failure(&error).await;
                }
            }
        }
    }

    async fn outbox_loop(self: Arc<Self>) {
        if let Err(error) = storage::recover_mtproto_outbox(self.pool.as_ref()).await {
            tracing::error!(%error, "Telegram MTProto recovery failed; delivery worker stopped");
            return;
        }
        loop {
            if let Err(error) = self.enqueue_notifications().await {
                tracing::warn!(%error, "Telegram notification enqueue pass failed");
            }
            let result = self.deliver_pending().await;
            if let Err(error) = result {
                tracing::warn!(error = %error, "Telegram outbox delivery pass failed");
            }
            tokio::time::sleep(WORKER_IDLE_DELAY).await;
        }
    }

    fn load_settings(&self) -> std::result::Result<(AppConfig, CredentialsConfig), &'static str> {
        let config = AppConfig::load_from_path(&self.config_path)
            .map_err(|_| "Telegram config could not be loaded.")?;
        config
            .telegram
            .validate()
            .map_err(|_| "Telegram configuration is invalid.")?;
        if !config.telegram.enabled {
            return Ok((config, CredentialsConfig::default()));
        }
        let credentials = CredentialsConfig::load_from_path(&self.credentials_path)
            .map_err(|_| "Telegram credentials could not be loaded.")?
            .with_env_fallbacks();
        if config.telegram.enabled {
            let token = credentials
                .telegram_bot_token
                .as_deref()
                .filter(|token| !token.trim().is_empty())
                .ok_or("Telegram bot token is not configured.")?;
            validate_telegram_bot_token(token)
                .map_err(|_| "Telegram bot token has an invalid format.")?;
        }
        Ok((config, credentials))
    }

    async fn set_status_error(
        &self,
        category: &str,
        bot_id: Option<i64>,
        fingerprint: Option<&str>,
    ) {
        let last_error = status_error(category);
        if let Err(error) = storage::set_status(
            self.pool.as_ref(),
            "error",
            bot_id,
            None,
            fingerprint,
            Some(last_error),
        )
        .await
        {
            tracing::warn!(error = %error, "failed to update Telegram status");
        }
    }

    async fn ingest(
        &self,
        bot: &BotIdentity,
        update: TelegramUpdate,
        allowed_user_ids: &[i64],
        allowed_group_ids: &[i64],
        fingerprint: &str,
    ) -> Result<()> {
        if let Some(message) = update.message.as_ref() {
            if let Some(code) =
                pairing::pairing_control(message.text.as_deref(), bot.username.as_deref())
            {
                let user = message.from.as_ref();
                let eligible = user.is_some_and(|user| {
                    message.chat.kind == "private"
                        && message.sender_chat.is_none()
                        && user.id == message.chat.id
                        && !user.is_bot
                        && user.id != bot.id
                        && valid_telegram_user_id(user.id)
                        && (1..=4_503_599_627_370_495).contains(&message.message_id)
                });
                let code_hash = code.as_deref().map(rushdino_common::digest::sha256_hex);
                pairing_storage::ingest_pairing_control(
                    self.pool.as_ref(),
                    bot.id,
                    update.update_id,
                    message,
                    fingerprint,
                    code_hash.as_deref(),
                    eligible,
                )
                .await?;
                return Ok(());
            }
        }
        let owner = match update.message.as_ref().filter(|message| {
            message.chat.kind == "private"
                && message.sender_chat.is_none()
                && message.from.as_ref().is_some_and(|user| {
                    user.id == message.chat.id
                        && !user.is_bot
                        && user.id != bot.id
                        && valid_telegram_user_id(user.id)
                })
        }) {
            Some(message) => {
                let user_id = message
                    .from
                    .as_ref()
                    .map(|user| user.id)
                    .expect("filtered Telegram message has a sender");
                pairing_storage::is_owner(
                    self.pool.as_ref(),
                    allowed_user_ids,
                    fingerprint,
                    bot.id,
                    user_id,
                )
                .await?
            }
            None => false,
        };
        let accepted = update.message.as_ref().is_some_and(|message| {
            if message
                .text
                .as_ref()
                .is_none_or(|text| text.trim().is_empty())
            {
                return false;
            }
            let Some(user) = message.from.as_ref() else {
                return false;
            };
            if user.id == bot.id || !valid_telegram_user_id(user.id) {
                return false;
            }
            match message.chat.kind.as_str() {
                "private" => {
                    message.sender_chat.is_none()
                        && !user.is_bot
                        && user.id == message.chat.id
                        && (1..=4_503_599_627_370_495).contains(&message.message_id)
                        && owner
                }
                "group" | "supergroup" => {
                    message.sender_chat.is_none()
                        && valid_telegram_group_id(message.chat.id)
                        && allowed_group_ids.contains(&message.chat.id)
                        && (1..=4_503_599_627_370_495).contains(&message.message_id)
                        && message.message_thread_id.is_none_or(|thread_id| {
                            (1..=4_503_599_627_370_495).contains(&thread_id)
                        })
                        && message
                            .text
                            .as_ref()
                            .is_some_and(|text| check_body_size(text.len()).is_ok())
                }
                _ => false,
            }
        });
        let direct_addressed = update
            .message
            .as_ref()
            .is_some_and(|message| is_directly_addressed(message, bot.id, bot.username.as_deref()));
        storage::ingest_update(
            self.pool.as_ref(),
            bot.id,
            update.update_id,
            update.message.as_ref(),
            accepted,
            direct_addressed,
        )
        .await
    }
}

fn valid_telegram_user_id(user_id: i64) -> bool {
    user_id > 0 && user_id <= 4_503_599_627_370_495
}

fn valid_telegram_group_id(chat_id: i64) -> bool {
    (-4_503_599_627_370_495..0).contains(&chat_id)
}

fn is_directly_addressed(
    message: &client::TelegramMessage,
    bot_id: i64,
    bot_username: Option<&str>,
) -> bool {
    let replied_to_bot = message
        .reply_to_message
        .as_ref()
        .and_then(|reply| reply.from.as_ref())
        .is_some_and(|author| author.id == bot_id);
    if replied_to_bot {
        return true;
    }
    let Some(bot_username) = bot_username
        .map(str::trim)
        .filter(|username| !username.is_empty())
    else {
        return false;
    };
    let expected_mention = format!("@{bot_username}");
    for entity in &message.entities {
        match entity.kind.as_str() {
            "mention" => {
                if message
                    .text
                    .as_deref()
                    .and_then(|text| entity_text(text, entity))
                    .is_some_and(|mention| mention.eq_ignore_ascii_case(&expected_mention))
                {
                    return true;
                }
            }
            "text_mention" => {
                if entity.user.as_ref().is_some_and(|user| user.id == bot_id) {
                    return true;
                }
            }
            "bot_command"
                if message
                    .text
                    .as_deref()
                    .and_then(|text| entity_text(text, entity))
                    .is_some_and(|command| command_mentions_bot(command, bot_username)) =>
            {
                return true;
            }
            _ => {}
        }
    }
    message
        .text
        .as_deref()
        .and_then(|text| text.split_whitespace().next())
        .is_some_and(|command| command_mentions_bot(command, bot_username))
}

fn command_mentions_bot(command: &str, bot_username: &str) -> bool {
    command
        .strip_prefix('/')
        .and_then(|command| command.split_once('@').map(|(_, username)| username))
        .is_some_and(|username| username.eq_ignore_ascii_case(bot_username))
}

fn entity_text<'a>(text: &'a str, entity: &client::TelegramMessageEntity) -> Option<&'a str> {
    let end = entity.offset.checked_add(entity.length)?;
    let start = utf16_byte_index(text, entity.offset)?;
    let end = utf16_byte_index(text, end)?;
    text.get(start..end)
}

fn utf16_byte_index(text: &str, target: u32) -> Option<usize> {
    let mut units = 0_u32;
    for (byte_index, character) in text.char_indices() {
        if units == target {
            return Some(byte_index);
        }
        units = units.checked_add(character.len_utf16() as u32)?;
        if units > target {
            return None;
        }
    }
    (units == target).then_some(text.len())
}

fn connection_fingerprint(token: &str, api_base_url: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(api_base_url.as_bytes());
    hasher.update([0]);
    hasher.update(token.as_bytes());
    hex::encode(hasher.finalize())
}

fn status_error(category: &str) -> &'static str {
    match category {
        "telegram_authentication_failed" => "Telegram rejected the bot credentials.",
        "polling_conflict" => {
            "Telegram returned a polling conflict. Check for another poller or an active webhook."
        }
        "telegram_rate_limited" => "Telegram rate limited a request; delivery will retry.",
        "invalid_telegram_bot_identity" => "Telegram returned an invalid bot identity.",
        "invalid_telegram_response" => "Telegram returned an invalid API response.",
        "telegram_client_unavailable" => "The Telegram HTTP client could not be initialized.",
        "telegram_unreachable" | "telegram_unavailable" => "Telegram could not be reached.",
        _ => "Telegram rejected the request.",
    }
}

async fn sleep_after_api_failure(error: &ApiFailure) {
    let seconds = error
        .retry_after_secs
        .map(|seconds| seconds.clamp(1, 3600))
        .unwrap_or(POLL_RETRY_DELAY.as_secs());
    tokio::time::sleep(Duration::from_secs(seconds)).await;
}
