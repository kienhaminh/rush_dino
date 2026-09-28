use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Extension, Json,
};
use chrono::{Duration, Utc};
use rushdino_common::{
    config::validate_telegram_bot_token, AppConfig, AppError, CredentialsConfig, Result,
};
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{orchestration::AuthenticatedOperator, state::AppState};

use super::{
    client::TelegramClient, connection_fingerprint, pairing_storage, storage,
    valid_telegram_user_id,
};

const PAIRING_TTL: Duration = Duration::minutes(10);

#[derive(Serialize)]
pub(crate) struct CreatePairingResponse {
    code: String,
    deep_link: String,
    expires_at: String,
    bot_username: String,
}

#[derive(Serialize)]
pub(crate) struct PairingStatusResponse {
    state: String,
    expires_at: Option<String>,
    bot_username: Option<String>,
    paired_users: Vec<pairing_storage::PairedUser>,
}

#[derive(Serialize)]
pub(crate) struct PairingMutationResponse {
    ok: bool,
}

pub async fn create_pairing(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
) -> std::result::Result<Json<CreatePairingResponse>, Response> {
    require_operator(&state, principal).map_err(IntoResponse::into_response)?;
    create_pairing_inner(&state)
        .await
        .map(Json)
        .map_err(IntoResponse::into_response)
}

async fn create_pairing_inner(state: &AppState) -> Result<CreatePairingResponse> {
    let (initial_config, initial_credentials) = load_settings(state)?;
    let token = required_token(&initial_credentials)?;
    validate_telegram_bot_token(token)?;
    let initial_fingerprint = connection_fingerprint(token, &initial_config.telegram.api_base_url);
    let api = TelegramClient::new(&initial_config.telegram.api_base_url, token)
        .map_err(|error| AppError::Validation(super::status_error(error.category).to_owned()))?;
    let bot = api
        .get_me()
        .await
        .map_err(|error| AppError::Validation(super::status_error(error.category).to_owned()))?;
    let username = bot
        .username
        .as_deref()
        .filter(|username| valid_bot_username(username))
        .ok_or_else(|| {
            AppError::Validation("Telegram bot does not have a usable username.".to_owned())
        })?
        .to_owned();

    let (mut config, credentials) = load_settings(state)?;
    let current_token = required_token(&credentials)?;
    validate_telegram_bot_token(current_token)?;
    let fingerprint = connection_fingerprint(current_token, &config.telegram.api_base_url);
    if fingerprint != initial_fingerprint {
        return Err(AppError::Validation(
            "Telegram settings changed while the bot was being verified; retry pairing.".to_owned(),
        ));
    }
    config.telegram.enabled = true;

    storage::upsert_bot_identity(state.pool().as_ref(), bot.id, &username).await?;
    let code = format!(
        "{:032x}{:032x}",
        Uuid::new_v4().as_u128(),
        Uuid::new_v4().as_u128()
    )
    .chars()
    .take(40)
    .collect::<String>();
    let code_hash = hash_code(&code);
    let expires_at = (Utc::now() + PAIRING_TTL).to_rfc3339();
    let session_id = pairing_storage::start_pairing_session(
        state.pool().as_ref(),
        &code_hash,
        &fingerprint,
        bot.id,
        &username,
        &expires_at,
    )
    .await?;
    if let Err(error) = config.save_to_path(&state.config_path) {
        if let Err(cancel_error) =
            pairing_storage::cancel_pairing_session(state.pool().as_ref(), &session_id).await
        {
            tracing::warn!(error = %cancel_error, "failed to cancel Telegram pairing after config save failure");
        }
        return Err(error);
    }

    Ok(CreatePairingResponse {
        code: code.clone(),
        deep_link: format!("https://t.me/{username}?start=rushdino_{code}"),
        expires_at,
        bot_username: username,
    })
}

pub async fn get_pairing(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
) -> std::result::Result<Json<PairingStatusResponse>, Response> {
    require_operator(&state, principal).map_err(IntoResponse::into_response)?;
    get_pairing_inner(&state)
        .await
        .map(Json)
        .map_err(IntoResponse::into_response)
}

async fn get_pairing_inner(state: &AppState) -> Result<PairingStatusResponse> {
    let config = AppConfig::load_from_path(&state.config_path)?;
    config.telegram.validate()?;
    let credentials =
        CredentialsConfig::load_from_path(&state.credentials_path)?.with_env_fallbacks();
    let fingerprint = credentials
        .telegram_bot_token
        .as_deref()
        .filter(|token| !token.trim().is_empty())
        .map(|token| {
            validate_telegram_bot_token(token)?;
            Ok::<_, AppError>(connection_fingerprint(token, &config.telegram.api_base_url))
        })
        .transpose()?;
    let snapshot =
        pairing_storage::pairing_snapshot(state.pool().as_ref(), fingerprint.as_deref()).await?;
    Ok(PairingStatusResponse {
        state: snapshot.state,
        expires_at: snapshot.expires_at,
        bot_username: snapshot.bot_username,
        paired_users: snapshot.paired_users,
    })
}

pub async fn cancel_pairing(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
) -> std::result::Result<Json<PairingMutationResponse>, Response> {
    require_operator(&state, principal).map_err(IntoResponse::into_response)?;
    cancel_pairing_inner(&state)
        .await
        .map(|()| Json(PairingMutationResponse { ok: true }))
        .map_err(IntoResponse::into_response)
}

async fn cancel_pairing_inner(state: &AppState) -> Result<()> {
    let (config, credentials) = load_settings(state)?;
    let Some(token) = credentials
        .telegram_bot_token
        .as_deref()
        .filter(|token| !token.trim().is_empty())
    else {
        return Ok(());
    };
    validate_telegram_bot_token(token)?;
    let fingerprint = connection_fingerprint(token, &config.telegram.api_base_url);
    pairing_storage::cancel_pending_pairings(state.pool().as_ref(), &fingerprint).await
}

pub async fn revoke_user(
    State(state): State<AppState>,
    Path(user_id): Path<i64>,
    principal: Option<Extension<AuthenticatedOperator>>,
) -> std::result::Result<Json<PairingMutationResponse>, Response> {
    require_operator(&state, principal).map_err(IntoResponse::into_response)?;
    if !valid_telegram_user_id(user_id) {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "invalid_telegram_user_id"})),
        )
            .into_response());
    }
    revoke_user_inner(&state, user_id)
        .await
        .map(|()| Json(PairingMutationResponse { ok: true }))
        .map_err(IntoResponse::into_response)
}

async fn revoke_user_inner(state: &AppState, user_id: i64) -> Result<()> {
    let (config, credentials) = load_settings(state)?;
    let Some(token) = credentials
        .telegram_bot_token
        .as_deref()
        .filter(|token| !token.trim().is_empty())
    else {
        return Ok(());
    };
    validate_telegram_bot_token(token)?;
    let fingerprint = connection_fingerprint(token, &config.telegram.api_base_url);
    pairing_storage::revoke_paired_user(state.pool().as_ref(), &fingerprint, user_id).await
}

fn require_operator(
    state: &AppState,
    principal: Option<Extension<AuthenticatedOperator>>,
) -> std::result::Result<(), (StatusCode, Json<serde_json::Value>)> {
    let signed = matches!(
        (state.orchestration.principal(), principal),
        (Some(expected), Some(Extension(actual))) if expected.id == actual.id
    );
    if signed {
        Ok(())
    } else {
        Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({"error": "sign the request with the configured operator credential"})),
        ))
    }
}

fn load_settings(state: &AppState) -> Result<(AppConfig, CredentialsConfig)> {
    let config = AppConfig::load_from_path(&state.config_path)?;
    config.telegram.validate()?;
    let credentials =
        CredentialsConfig::load_from_path(&state.credentials_path)?.with_env_fallbacks();
    Ok((config, credentials))
}

fn required_token(credentials: &CredentialsConfig) -> Result<&str> {
    let token = credentials
        .telegram_bot_token
        .as_deref()
        .filter(|token| !token.trim().is_empty())
        .ok_or_else(|| AppError::Validation("Telegram bot token is not configured.".to_owned()))?;
    Ok(token)
}

fn valid_bot_username(username: &str) -> bool {
    (5..=32).contains(&username.len())
        && username
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

pub(super) fn pairing_control(
    text: Option<&str>,
    bot_username: Option<&str>,
) -> Option<Option<String>> {
    let text = text?;
    let mut parts = text.split_whitespace();
    let first = parts.next()?;
    let (command_token, mention_matches) = if let Some(mention) = first.strip_prefix('@') {
        let command = parts.next()?;
        if !command.starts_with('/') {
            return None;
        }
        (
            command,
            bot_username.is_some_and(|username| mention.eq_ignore_ascii_case(username)),
        )
    } else {
        (first, true)
    };
    let (command, target) = command_token
        .strip_prefix('/')?
        .split_once('@')
        .map_or_else(
            || (command_token.strip_prefix('/').unwrap_or_default(), None),
            |(command, target)| (command, Some(target)),
        );
    let addressed_here = mention_matches
        && target.is_none_or(|target| {
            bot_username.is_some_and(|username| target.eq_ignore_ascii_case(username))
        });
    if command.eq_ignore_ascii_case("pair") {
        let code = parts.next();
        let extra = parts.next().is_some();
        return Some(if addressed_here && !extra {
            code.and_then(normalize_code)
        } else {
            None
        });
    }
    if !command.eq_ignore_ascii_case("start") {
        return None;
    }
    let payload = parts.next()?;
    let code = payload.strip_prefix("rushdino_")?;
    let extra = parts.next().is_some();
    Some(if addressed_here && !extra {
        normalize_code(code)
    } else {
        None
    })
}

fn normalize_code(code: &str) -> Option<String> {
    (code.len() == 40 && code.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| code.to_ascii_lowercase())
}

pub(super) fn hash_code(code: &str) -> String {
    hex::encode(Sha256::digest(code.as_bytes()))
}
