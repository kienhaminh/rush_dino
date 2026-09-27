//! Config API routes — read and update AppConfig / CredentialsConfig from the UI.
//!
//! GET  /api/config        — return current AppConfig as JSON
//! PATCH /api/config       — merge JSON patch into AppConfig, save to disk
//! GET  /api/credentials   — return CredentialsConfig as JSON
//! PATCH /api/credentials  — merge JSON patch, skip fields whose value is "***"

use axum::{extract::State, Json};
use serde_json::Value;

use rushdino_common::{AppConfig, AppError, CredentialsConfig, Result};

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
    Json(patch): Json<Value>,
) -> Result<Json<Value>> {
    // Load the current config from disk, then merge the patch on top.
    let current = AppConfig::load_from_path(&state.config_path)?;
    let mut current_value = serde_json::to_value(&current)
        .map_err(|e| AppError::Validation(format!("serialization error: {e}")))?;
    json_merge(&mut current_value, patch);

    // Validate by deserializing into AppConfig before saving.
    let updated: AppConfig = serde_json::from_value(current_value)
        .map_err(|e| AppError::Validation(format!("invalid config: {e}")))?;
    let credentials = CredentialsConfig::load_from_path(&state.credentials_path)?;
    validate_telegram_configuration(&updated, &credentials)?;
    updated.save_to_path(&state.config_path)?;
    state.orchestration.spend.set_limits(updated.limits.clone());
    state
        .orchestration
        .spend
        .set_experiment_limits(&updated.experiments);
    state
        .orchestration
        .safety
        .auto_pause
        .set_threshold(updated.limits.consecutive_failures_before_pause);
    if execution_runtime_reload_required_from_config(&current, &updated) {
        crate::refresh_engine_provider(&state).await?;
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
/// `gemini_api_key`, `api_secret`.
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
        "typesafe_api_key",
        "gemini_api_key",
        "api_secret",
        "telegram_bot_token",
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
    Json(patch): Json<Value>,
) -> Result<Json<Value>> {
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
    let config = AppConfig::load_from_path(&state.config_path)?;
    validate_telegram_configuration(&config, &updated)?;
    tracing::info!(
        path = %state.credentials_path.display(),
        "saving credentials to disk"
    );
    updated.save_to_path(&state.credentials_path)?;
    if execution_runtime_reload_required_from_credentials(&current, &updated) {
        crate::refresh_engine_provider(&state).await?;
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

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;

fn execution_runtime_reload_required_from_config(current: &AppConfig, updated: &AppConfig) -> bool {
    current.agent.tool_evaluation != updated.agent.tool_evaluation
        || current.agent.tool_selection != updated.agent.tool_selection
        || current.default_profile_id != updated.default_profile_id
        || current.knowledge_graph.enabled != updated.knowledge_graph.enabled
}

fn mcp_reload_required(current: &AppConfig, updated: &AppConfig) -> bool {
    current.mcp_servers != updated.mcp_servers
}

fn execution_runtime_reload_required_from_credentials(
    current: &CredentialsConfig,
    updated: &CredentialsConfig,
) -> bool {
    current.typesafe_api_key != updated.typesafe_api_key
        || current.openai_api_key != updated.openai_api_key
        || current.anthropic_api_key != updated.anthropic_api_key
        || current.profiles != updated.profiles
        || current.brave_api_key != updated.brave_api_key
        || current.gemini_api_key != updated.gemini_api_key
        || current.telegram_bot_token != updated.telegram_bot_token
}

fn validate_telegram_configuration(
    config: &AppConfig,
    credentials: &CredentialsConfig,
) -> Result<()> {
    config.telegram.validate()?;
    if config.telegram.enabled {
        let effective_credentials = credentials.clone().with_env_fallbacks();
        let token = effective_credentials
            .telegram_bot_token
            .as_deref()
            .filter(|token| !token.trim().is_empty())
            .ok_or_else(|| {
                AppError::Validation(
                    "credentials.telegram_bot_token is required when Telegram is enabled"
                        .to_owned(),
                )
            })?;
        rushdino_common::config::validate_telegram_bot_token(token)?;
    }
    Ok(())
}
