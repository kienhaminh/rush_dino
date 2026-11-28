use std::time::Instant;

use axum::{extract::State, Json};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, AppError, CredentialsConfig, Result,
};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::{
    state::{PendingOpenRouterOAuthSession, OPENROUTER_OAUTH_TTL},
    AppState,
};

const MAX_STATE_LENGTH: usize = 256;

#[derive(Debug, Deserialize)]
pub struct ConnectStartRequest {
    callback_url: String,
    state: String,
}

#[derive(Debug, Serialize)]
pub struct ConnectStartResponse {
    profile_id: String,
    session_id: String,
    auth_url: String,
}

#[derive(Debug, Deserialize)]
pub struct ConnectCompleteRequest {
    session_id: String,
    redirect_url: String,
}

#[derive(Debug, Deserialize)]
pub struct ConnectCancelRequest {
    session_id: String,
}

pub async fn connect_start(
    State(state): State<AppState>,
    Json(payload): Json<ConnectStartRequest>,
) -> Result<Json<ConnectStartResponse>> {
    validate_callback_url(&payload.callback_url)?;
    if payload.state.trim().is_empty() || payload.state.len() > MAX_STATE_LENGTH {
        return Err(AppError::Validation(
            "OpenRouter OAuth state is missing or too long".into(),
        ));
    }

    let profile_id = uuid::Uuid::new_v4().to_string();
    let session_id = uuid::Uuid::new_v4().to_string();
    let login = rushdino_auth::oauth_pkce::openrouter::start_openrouter_login(
        &payload.callback_url,
        &payload.state,
    );
    let response = ConnectStartResponse {
        profile_id: profile_id.clone(),
        session_id: session_id.clone(),
        auth_url: login.auth_url.clone(),
    };
    state
        .pending_openrouter_oauth
        .insert(
            session_id,
            PendingOpenRouterOAuthSession {
                profile_id,
                verifier: login.verifier,
                state: login.state,
                callback_url: payload.callback_url,
                created_at: Instant::now(),
                completing: false,
            },
        )
        .await;

    Ok(Json(response))
}

pub async fn connect_complete(
    State(state): State<AppState>,
    Json(payload): Json<ConnectCompleteRequest>,
) -> Result<Json<serde_json::Value>> {
    let pending = state
        .pending_openrouter_oauth
        .begin_completion(&payload.session_id, OPENROUTER_OAUTH_TTL, Instant::now())
        .await
        .ok_or_else(|| {
            AppError::Validation(
                "OpenRouter OAuth session expired or was not found. Start again.".into(),
            )
        })?;

    let code = match parse_redirect(&payload.redirect_url, &pending.callback_url, &pending.state) {
        Ok(code) => code,
        Err(error) => {
            state
                .pending_openrouter_oauth
                .cancel(&payload.session_id)
                .await;
            return Err(error);
        }
    };

    let token_url = state.openrouter_oauth_endpoint().await;
    let api_key = match rushdino_auth::oauth_pkce::openrouter::exchange_openrouter_code(
        &token_url,
        &code,
        &pending.verifier,
    )
    .await
    {
        Ok(api_key) => api_key,
        Err(error) => {
            state
                .pending_openrouter_oauth
                .cancel(&payload.session_id)
                .await;
            return Err(error);
        }
    };

    let profile = ProviderProfile {
        id: pending.profile_id.clone(),
        name: "OpenRouter".into(),
        provider_kind: Provider::OpenRouter,
        auth_method: AuthMethod::ApiKey,
        base_url: None,
    };
    let config_guard = state.runtime.config_write_lock.lock().await;
    let config_file_guard = state.runtime.lock_config_file().await?;
    state
        .pending_openrouter_oauth
        .finish_if_active(&payload.session_id, || {
            persist_profile(&state, &profile, api_key)
        })
        .await?;
    drop(config_file_guard);
    drop(config_guard);

    let _ = crate::refresh_engine_provider(&state).await;
    crate::provider_profiles::sync_openrouter_profile(&state, &profile);

    Ok(Json(serde_json::json!({
        "status": "connected",
        "profile_id": profile.id
    })))
}

pub async fn connect_cancel(
    State(state): State<AppState>,
    Json(payload): Json<ConnectCancelRequest>,
) -> Json<serde_json::Value> {
    state
        .pending_openrouter_oauth
        .cancel(&payload.session_id)
        .await;
    Json(serde_json::json!({ "status": "cancelled" }))
}

fn validate_callback_url(callback_url: &str) -> Result<()> {
    let url = Url::parse(callback_url)
        .map_err(|_| AppError::Validation("Invalid OpenRouter OAuth callback URL".into()))?;
    let port = url.port();
    let expected = port.map(|port| format!("http://localhost:{port}/openrouter/callback"));
    if url.scheme() != "http"
        || url.host_str() != Some("localhost")
        || port.is_none_or(|port| port == 0)
        || url.username() != ""
        || url.password().is_some()
        || url.path() != "/openrouter/callback"
        || url.query().is_some()
        || url.fragment().is_some()
        || expected.as_deref() != Some(callback_url)
    {
        return Err(AppError::Validation(
            "OpenRouter OAuth callback must be http://localhost:<port>/openrouter/callback".into(),
        ));
    }
    Ok(())
}

fn parse_redirect(redirect_url: &str, callback_url: &str, expected_state: &str) -> Result<String> {
    let (base, _) = redirect_url.split_once('?').ok_or_else(invalid_redirect)?;
    if base != callback_url {
        return Err(invalid_redirect());
    }
    let url = Url::parse(redirect_url).map_err(|_| invalid_redirect())?;
    if url.fragment().is_some() || url.username() != "" || url.password().is_some() {
        return Err(invalid_redirect());
    }

    let mut code = None;
    let mut state = None;
    for (key, value) in url.query_pairs() {
        let slot = match key.as_ref() {
            "code" => &mut code,
            "state" => &mut state,
            _ => return Err(invalid_redirect()),
        };
        if slot.replace(value.into_owned()).is_some() {
            return Err(invalid_redirect());
        }
    }

    let code = code
        .filter(|code| !code.is_empty())
        .ok_or_else(invalid_redirect)?;
    let state = state
        .filter(|state| !state.is_empty())
        .ok_or_else(invalid_redirect)?;
    if state != expected_state {
        return Err(AppError::Validation(
            "OpenRouter OAuth state mismatch. Start again.".into(),
        ));
    }
    Ok(code)
}

fn invalid_redirect() -> AppError {
    AppError::Validation("Invalid OpenRouter OAuth redirect URL".into())
}

fn persist_profile(state: &AppState, profile: &ProviderProfile, api_key: String) -> Result<()> {
    let mut config = AppConfig::load_from_path(&state.config_path)?;
    let mut credentials = CredentialsConfig::load_from_path(&state.credentials_path)?;
    if config
        .profiles
        .iter()
        .any(|existing| existing.id == profile.id)
        || credentials.profiles.contains_key(&profile.id)
    {
        return Err(AppError::Conflict(
            "OpenRouter profile identifier already exists".into(),
        ));
    }

    config.profiles.push(profile.clone());
    let original_credentials = if state.credentials_path.exists() {
        Some(std::fs::read(&state.credentials_path)?)
    } else {
        None
    };
    credentials.profiles.insert(
        profile.id.clone(),
        ProfileSecrets {
            api_key: Some(api_key),
            ..ProfileSecrets::default()
        },
    );
    credentials.save_to_path(&state.credentials_path)?;
    if let Err(error) = config.save_to_path(&state.config_path) {
        restore_file(&state.credentials_path, original_credentials.as_deref());
        return Err(error);
    }
    Ok(())
}

fn restore_file(path: &std::path::Path, contents: Option<&[u8]>) {
    match contents {
        Some(contents) => {
            if let Err(error) = std::fs::write(path, contents) {
                tracing::error!(%error, "failed to restore credentials after profile save failure");
            }
        }
        None => {
            if let Err(error) = std::fs::remove_file(path) {
                if error.kind() != std::io::ErrorKind::NotFound {
                    tracing::error!(%error, "failed to remove credentials after profile save failure");
                }
            }
        }
    }
}
