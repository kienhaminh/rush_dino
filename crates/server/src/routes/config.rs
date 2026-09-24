//! Config API routes — read and update AppConfig / CredentialsConfig from the UI.
//!
//! GET  /api/config        — return current AppConfig as JSON
//! PATCH /api/config       — merge JSON patch into AppConfig, save to disk
//! GET  /api/credentials   — return CredentialsConfig as JSON
//! PATCH /api/credentials  — merge JSON patch, skip fields whose value is "***"

use crate::orchestration::{AuthenticatedOperator, PilotApiError};
use axum::{extract::State, Extension, Json};
use serde_json::Value;
use std::sync::Arc;

use rushdino_common::{AppConfig, AppError, CredentialsConfig, Result};
use rushdino_gateway::ChannelAdapter;

use crate::state::AppState;

/// Redaction sentinel — used when the UI sends "***" to mean "unchanged".
const REDACTED: &str = "***";

/// GET /api/config — return the on-disk AppConfig as JSON.
pub async fn get_config(State(state): State<AppState>) -> Result<Json<Value>> {
    let config = AppConfig::load_from_path(&state.config_path)?;
    let value = serde_json::to_value(&config)
        .map_err(|e| AppError::Validation(format!("serialization error: {e}")))?;
    Ok(Json(value))
}

/// PATCH /api/config — deep-merge the JSON body into the current config and save.
pub async fn patch_config(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Json(patch): Json<Value>,
) -> std::result::Result<Json<Value>, PilotApiError> {
    crate::routes::ensure_legacy_execution_allowed(&state)?;
    // Load the current config from disk, then merge the patch on top.
    let current = AppConfig::load_from_path(&state.config_path)?;
    if patch.get("orchestration").is_some()
        || state.orchestration.control_active()
        || current.orchestration.pilot.is_some()
    {
        state
            .orchestration
            .authorize(principal.as_ref().map(|p| &p.0))?;
    }
    let mut current_value = serde_json::to_value(&current)
        .map_err(|e| AppError::Validation(format!("serialization error: {e}")))?;
    json_merge(&mut current_value, patch);

    // Validate by deserializing into AppConfig before saving.
    let updated: AppConfig = serde_json::from_value(current_value)
        .map_err(|e| AppError::Validation(format!("invalid config: {e}")))?;
    if current.orchestration != updated.orchestration
        || (state.orchestration.control_active()
            && (!updated.security.hmac_auth_enabled
                || updated.security.dashboard_auth_enabled
                || current.data_dir != updated.data_dir
                || current.db_path != updated.db_path))
    {
        return Err(PilotApiError::restart_required());
    }
    validate_security_config(&updated)?;
    updated.save_to_path(&state.config_path)?;
    let credentials = CredentialsConfig::load_from_path(&state.credentials_path)?;
    if execution_runtime_reload_required_from_config(&current, &updated) {
        crate::refresh_engine_provider(&state).await?;

        // Reset all sessions to avoid replaying stale context to the new provider.
        if let Some(engine) = state.engine_opt() {
            let _ = engine.reset_all_sessions().await;
        }
        let _ = state.runtime.broadcast_tx().send(serde_json::json!({
            "type": "session_reset",
        }));
    }
    if gateway_runtime_reload_required_from_config(&current, &updated) {
        reconcile_gateway_adapters(&state, &updated, &credentials).await?;
    }
    if mcp_reload_required(&current, &updated) {
        if let Some(engine) = state.engine_opt() {
            let registry = engine.tool_registry.clone();
            let manager = state.mcp_manager.clone();
            let servers = updated.mcp_servers.clone();
            tokio::spawn(async move {
                manager.reconcile_and_register(&servers, registry).await;
            });
        } else {
            // No engine yet — just reconcile so status is updated
            let manager = state.mcp_manager.clone();
            let servers = updated.mcp_servers.clone();
            tokio::spawn(async move {
                manager.reconcile(&servers).await;
            });
        }
    }

    let result = serde_json::to_value(&updated)
        .map_err(|e| AppError::Validation(format!("serialization error: {e}")))?;
    Ok(Json(result))
}

/// Serialize credentials with all secret-valued fields replaced by `REDACTED`.
/// This prevents raw API keys and tokens from leaking through the GET endpoint.
///
/// Top-level secret fields masked: `openai_api_key`, `anthropic_api_key`, `brave_api_key`,
/// `gemini_api_key`, `telegram_bot_token`, `discord_bot_token`, `slack_bot_token`,
/// `slack_app_token`, `api_secret`.
///
/// Nested `profiles` secrets masked: each `ProfileSecrets` entry may contain
/// `api_key`, `access_token`, and `refresh_token` — all masked here.
/// (`token_expires_at` is a timestamp integer, not a secret, so it is left unmasked.)
pub(super) fn mask_credentials_for_response(creds: &CredentialsConfig) -> serde_json::Value {
    let mut value = serde_json::to_value(creds)
        .unwrap_or_else(|_| serde_json::Value::Object(Default::default()));

    // Top-level secret string fields.
    let top_level_secret_fields = [
        "openai_api_key",
        "anthropic_api_key",
        "brave_api_key",
        "gemini_api_key",
        "telegram_bot_token",
        "discord_bot_token",
        "slack_bot_token",
        "slack_app_token",
        "api_secret",
    ];
    // Per-profile secret fields inside ProfileSecrets.
    let profile_secret_fields = ["api_key", "access_token", "refresh_token"];

    if let serde_json::Value::Object(ref mut map) = value {
        // Mask top-level secrets.
        for field in &top_level_secret_fields {
            if let Some(v) = map.get_mut(*field) {
                if !v.is_null() {
                    *v = serde_json::Value::String(REDACTED.to_owned());
                }
            }
        }

        // Mask secrets nested inside `profiles: HashMap<String, ProfileSecrets>`.
        if let Some(serde_json::Value::Object(ref mut profiles_map)) = map.get_mut("profiles") {
            for profile_entry in profiles_map.values_mut() {
                if let serde_json::Value::Object(ref mut profile) = profile_entry {
                    for field in &profile_secret_fields {
                        if let Some(v) = profile.get_mut(*field) {
                            if !v.is_null() {
                                *v = serde_json::Value::String(REDACTED.to_owned());
                            }
                        }
                    }
                }
            }
        }
    }
    value
}

/// GET /api/credentials — return CredentialsConfig with all secret fields masked as "***".
pub async fn get_credentials(State(state): State<AppState>) -> Result<Json<Value>> {
    let creds = CredentialsConfig::load_from_path(&state.credentials_path)?;
    Ok(Json(mask_credentials_for_response(&creds)))
}

/// PATCH /api/credentials — merge patch, skipping any field whose value is "***".
pub async fn patch_credentials(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Json(patch): Json<Value>,
) -> std::result::Result<Json<Value>, PilotApiError> {
    crate::routes::ensure_legacy_execution_allowed(&state)?;
    if state.orchestration.control_active() {
        state
            .orchestration
            .authorize(principal.as_ref().map(|p| &p.0))?;
    }
    let current = CredentialsConfig::load_from_path(&state.credentials_path)?;
    let mut current_value = serde_json::to_value(&current)
        .map_err(|e| AppError::Validation(format!("serialization error: {e}")))?;

    // Strip "***" sentinel values, then resolve any secret://uuid vault tokens
    // so the real credential value is written to disk, not the opaque reference.
    let patch = strip_redacted(patch);
    let patch = resolve_secrets_in_value(patch, &state.secret_vault).await;
    json_merge(&mut current_value, patch);

    let updated: CredentialsConfig = serde_json::from_value(current_value)
        .map_err(|e| AppError::Validation(format!("invalid credentials: {e}")))?;
    if state.orchestration.control_active() && current.api_secret != updated.api_secret {
        return Err(PilotApiError::restart_required());
    }
    tracing::info!(
        path = %state.credentials_path.display(),
        "saving credentials to disk"
    );
    updated.save_to_path(&state.credentials_path)?;
    if execution_runtime_reload_required_from_credentials(&current, &updated) {
        crate::refresh_engine_provider(&state).await?;
    }
    if gateway_runtime_reload_required_from_credentials(&current, &updated) {
        reconcile_gateway_adapters(
            &state,
            &AppConfig::load_from_path(&state.config_path)?,
            &updated,
        )
        .await?;
    }

    Ok(Json(mask_credentials_for_response(&updated)))
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Remove any string fields equal to "***" from a JSON value (recursive).
/// Fields that are null are also preserved to allow explicit clearing.
fn strip_redacted(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let filtered = map
                .into_iter()
                .filter_map(|(k, v)| {
                    if matches!(&v, Value::String(s) if s == REDACTED) {
                        None // skip — user didn't change this field
                    } else {
                        Some((k, strip_redacted(v)))
                    }
                })
                .collect();
            Value::Object(filtered)
        }
        Value::Array(arr) => Value::Array(arr.into_iter().map(strip_redacted).collect()),
        other => other,
    }
}

/// Recursively walk a JSON value and replace any `secret://uuid` tokens in
/// string fields with their real values from the vault.
fn resolve_secrets_in_value<'a>(
    value: Value,
    vault: &'a crate::secret_vault::SecretVault,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Value> + Send + 'a>> {
    Box::pin(async move {
        match value {
            Value::String(s) => Value::String(vault.resolve_in_string(&s).await),
            Value::Object(map) => {
                let mut resolved = serde_json::Map::new();
                for (k, v) in map {
                    resolved.insert(k, resolve_secrets_in_value(v, vault).await);
                }
                Value::Object(resolved)
            }
            Value::Array(arr) => {
                let mut resolved = Vec::with_capacity(arr.len());
                for v in arr {
                    resolved.push(resolve_secrets_in_value(v, vault).await);
                }
                Value::Array(resolved)
            }
            other => other,
        }
    })
}

/// Shallow/deep merge: `patch` values overwrite `base` values at the same path.
/// Objects are merged recursively; all other types are replaced.
fn json_merge(base: &mut Value, patch: Value) {
    match (base, patch) {
        (Value::Object(base_map), Value::Object(patch_map)) => {
            for (k, v) in patch_map {
                json_merge(base_map.entry(k).or_insert(Value::Null), v);
            }
        }
        (base, patch) => *base = patch,
    }
}

fn validate_security_config(config: &AppConfig) -> Result<()> {
    if config.security.dashboard_auth_enabled && config.security.hmac_auth_enabled {
        return Err(AppError::Validation(
            "dashboard auth cannot be enabled while HMAC auth is enabled".to_owned(),
        ));
    }

    Ok(())
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;

fn gateway_runtime_reload_required_from_config(current: &AppConfig, updated: &AppConfig) -> bool {
    current.allowed_chat_ids != updated.allowed_chat_ids
        || current.gateway.telegram.enabled != updated.gateway.telegram.enabled
        || current.gateway.telegram.access != updated.gateway.telegram.access
        || current.gateway.telegram.native_streaming != updated.gateway.telegram.native_streaming
        || current.gateway.discord.enabled != updated.gateway.discord.enabled
        || current.gateway.discord.access != updated.gateway.discord.access
        || current.gateway.slack.enabled != updated.gateway.slack.enabled
        || current.gateway.mobile.enabled != updated.gateway.mobile.enabled
        || current.gateway.mobile.publish_host != updated.gateway.mobile.publish_host
}

fn gateway_runtime_reload_required_from_credentials(
    current: &CredentialsConfig,
    updated: &CredentialsConfig,
) -> bool {
    current.telegram_bot_token != updated.telegram_bot_token
        || current.discord_bot_token != updated.discord_bot_token
        || current.slack_bot_token != updated.slack_bot_token
        || current.slack_app_token != updated.slack_app_token
}

fn execution_runtime_reload_required_from_config(current: &AppConfig, updated: &AppConfig) -> bool {
    current.default_profile_id != updated.default_profile_id
}

fn mcp_reload_required(current: &AppConfig, updated: &AppConfig) -> bool {
    current.mcp_servers != updated.mcp_servers
}

fn execution_runtime_reload_required_from_credentials(
    current: &CredentialsConfig,
    updated: &CredentialsConfig,
) -> bool {
    current.profiles != updated.profiles
        || current.brave_api_key != updated.brave_api_key
        || current.gemini_api_key != updated.gemini_api_key
}

async fn reconcile_gateway_adapters(
    state: &AppState,
    config: &AppConfig,
    credentials: &CredentialsConfig,
) -> Result<()> {
    reconcile_telegram_adapter(state, config, credentials).await?;
    reconcile_discord_adapter(state, config, credentials).await?;
    reconcile_slack_adapter(state, config, credentials).await?;
    reconcile_mobile_gateway_adapter(state, config).await?;
    Ok(())
}

async fn reconcile_telegram_adapter(
    state: &AppState,
    config: &AppConfig,
    credentials: &CredentialsConfig,
) -> Result<()> {
    if !config.gateway.telegram.enabled {
        state.gateway_control.remove_adapter("telegram").await?;
        state.gateway_state.reporter("telegram").disabled().await;
        return Ok(());
    }

    let Some(token) = credentials
        .telegram_bot_token
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    else {
        state.gateway_control.remove_adapter("telegram").await?;
        state
            .gateway_state
            .reporter("telegram")
            .degraded("telegram enabled but token missing")
            .await;
        return Ok(());
    };

    state
        .gateway_control
        .upsert_adapter(Arc::new(rushdino_telegram::TelegramAdapter::new(
            token.to_owned(),
            Arc::new(config.clone()),
        )) as Arc<dyn ChannelAdapter>)
        .await
}

async fn reconcile_discord_adapter(
    state: &AppState,
    config: &AppConfig,
    credentials: &CredentialsConfig,
) -> Result<()> {
    if !config.gateway.discord.enabled {
        state.gateway_control.remove_adapter("discord").await?;
        state.gateway_state.reporter("discord").disabled().await;
        return Ok(());
    }

    let Some(token) = credentials
        .discord_bot_token
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    else {
        state.gateway_control.remove_adapter("discord").await?;
        state
            .gateway_state
            .reporter("discord")
            .degraded("discord enabled but token missing")
            .await;
        return Ok(());
    };

    state
        .gateway_control
        .upsert_adapter(
            Arc::new(rushdino_discord::DiscordAdapter::new_with_allowlist(
                token,
                config.gateway.discord.allowed_user_ids.clone(),
            )) as Arc<dyn ChannelAdapter>,
        )
        .await
}

async fn reconcile_slack_adapter(
    state: &AppState,
    config: &AppConfig,
    credentials: &CredentialsConfig,
) -> Result<()> {
    if !config.gateway.slack.enabled {
        state.gateway_control.remove_adapter("slack").await?;
        state.gateway_state.reporter("slack").disabled().await;
        return Ok(());
    }

    let bot = credentials
        .slack_bot_token
        .as_deref()
        .filter(|value| !value.trim().is_empty());
    let app = credentials
        .slack_app_token
        .as_deref()
        .filter(|value| !value.trim().is_empty());
    let (Some(bot), Some(app)) = (bot, app) else {
        state.gateway_control.remove_adapter("slack").await?;
        state
            .gateway_state
            .reporter("slack")
            .degraded("slack enabled but tokens missing")
            .await;
        return Ok(());
    };

    state
        .gateway_control
        .upsert_adapter(Arc::new(rushdino_slack::SlackAdapter::new_with_allowlist(
            bot,
            app,
            config.gateway.slack.allowed_user_ids.clone(),
        )) as Arc<dyn ChannelAdapter>)
        .await
}

async fn reconcile_mobile_gateway_adapter(state: &AppState, config: &AppConfig) -> Result<()> {
    if !config.gateway.mobile.enabled {
        state.gateway_control.remove_adapter("mobile").await?;
        state.gateway_state.reporter("mobile").disabled().await;
        return Ok(());
    }

    state
        .gateway_control
        .upsert_adapter(state.mobile_gateway_adapter.clone() as Arc<dyn ChannelAdapter>)
        .await
}
