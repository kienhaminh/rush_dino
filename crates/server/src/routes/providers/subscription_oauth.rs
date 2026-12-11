use std::time::Instant;

use axum::{
    extract::{Path, Query, State},
    Json,
};
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};

use crate::pending_oauth::{OAuthOutcome, PendingOAuthSession};
use crate::provider_profiles::subscription_oauth::{
    finish_oauth_sign_in, get_oauth_profile, OAUTH_PENDING_TTL,
};
use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct StartOAuthResponse {
    pub session_id: String,
    pub auth_url: String,
    /// Whether RushDino receives the provider's redirect itself, so nothing needs pasting.
    pub callback_listening: bool,
}

#[derive(Debug, Deserialize)]
pub struct OAuthStatusQuery {
    pub session_id: String,
}

#[derive(Debug, Serialize)]
pub struct OAuthStatusResponse {
    /// `waiting`, `connected`, `failed` or `expired`.
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CompleteOAuthRequest {
    pub session_id: String,
    pub redirect_url: String,
}

pub async fn ensure_subscription_profile(
    State(state): State<AppState>,
    Path(kind): Path<String>,
) -> Result<Json<serde_json::Value>> {
    use rushdino_common::config::Provider;
    let kind = match kind.as_str() {
        "openai" => Provider::OpenAI,
        "anthropic" => Provider::Anthropic,
        _ => return Err(AppError::Validation("Choose ChatGPT or Claude.".into())),
    };
    let id = crate::provider_profiles::subscription_oauth::ensure_profile(&state, kind).await?;
    Ok(Json(serde_json::json!({ "id": id })))
}

pub async fn connect_profile_oauth_start(
    State(state): State<AppState>,
    Path(profile_id): Path<String>,
) -> Result<Json<StartOAuthResponse>> {
    let config = state.config_store().load_config()?;
    let profile = get_oauth_profile(&config, &profile_id)?;
    let login = rushdino_auth::start(&profile.provider_kind)?;
    let session_id = uuid::Uuid::new_v4().to_string();
    let auth_url = login.auth_url.clone();
    state.pending_oauth.insert(
        session_id.clone(),
        PendingOAuthSession::from_login(profile.id.clone(), login, Instant::now()),
    );

    let callback_listening = match rushdino_auth::local_callback(&profile.provider_kind) {
        Some((port, path)) => {
            state
                .oauth_callback
                .ensure_listening(&state, port, path, OAUTH_PENDING_TTL)
                .await
        }
        None => false,
    };

    Ok(Json(StartOAuthResponse {
        session_id,
        auth_url,
        callback_listening,
    }))
}

pub async fn connect_profile_oauth_complete(
    State(state): State<AppState>,
    Path(profile_id): Path<String>,
    Json(payload): Json<CompleteOAuthRequest>,
) -> Result<Json<serde_json::Value>> {
    let pending = state
        .pending_oauth
        .get(&payload.session_id)
        .ok_or_else(|| {
            AppError::Validation("OAuth session expired or was not found. Start again.".into())
        })?;
    if pending.profile_id != profile_id {
        return Err(AppError::Validation(
            "OAuth session does not match the selected profile. Start again.".into(),
        ));
    }
    finish_oauth_sign_in(&state, &payload.session_id, &payload.redirect_url).await?;
    Ok(Json(serde_json::json!({ "status": "connected" })))
}

pub async fn connect_profile_oauth_status(
    State(state): State<AppState>,
    Path(profile_id): Path<String>,
    Query(query): Query<OAuthStatusQuery>,
) -> Result<Json<OAuthStatusResponse>> {
    if let Some(pending) = state.pending_oauth.get(&query.session_id) {
        if pending.profile_id != profile_id {
            return Err(AppError::NotFound("OAuth session not found".into()));
        }
        return Ok(Json(OAuthStatusResponse {
            status: "waiting",
            message: None,
        }));
    }
    Ok(Json(match state.pending_oauth.outcome(&query.session_id) {
        Some(OAuthOutcome::Connected) => OAuthStatusResponse {
            status: "connected",
            message: None,
        },
        Some(OAuthOutcome::Failed(message)) => OAuthStatusResponse {
            status: "failed",
            message: Some(message),
        },
        None => OAuthStatusResponse {
            status: "expired",
            message: None,
        },
    }))
}
