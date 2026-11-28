//! Config API routes — read and update AppConfig / CredentialsConfig from the UI.
//!
//! GET  /api/config        — return current AppConfig as JSON
//! PATCH /api/config       — merge JSON patch into AppConfig, save to disk
//! GET  /api/credentials   — return CredentialsConfig as JSON
//! PATCH /api/credentials  — merge JSON patch, skip fields whose value is "***"

use std::sync::Arc;

use axum::{extract::State, Json};
use serde_json::Value;

use rushdino_common::{config::agent_access, AppConfig, AppError, CredentialsConfig, Result};

use crate::state::AppState;

/// Redaction sentinel — used when the UI sends "***" to mean "unchanged".
const REDACTED: &str = "***";

/// GET /api/config — return the on-disk AppConfig as JSON; Main's token reads it redacted.
pub async fn get_config(
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
) -> Result<Json<Value>> {
    let config = AppConfig::load_from_path(&state.config_path)?;
    let credentials = CredentialsConfig::load_from_path(&state.credentials_path)?;
    config_response(&config, credentials, &agent)
}

/// The saved config plus `agent.typesafe_key_set` (including `TYPESAFE_API_KEY`).
/// A PATCH that sends it back is ignored. An agent reads secrets redacted (ADR 0064).
fn config_response(
    config: &AppConfig,
    credentials: CredentialsConfig,
    agent: &crate::routes::RequestCaller,
) -> Result<Json<Value>> {
    let credentials = credentials.with_env_fallbacks();
    let mut value = serde_json::to_value(config)
        .map_err(|e| AppError::Validation(format!("serialization error: {e}")))?;
    value["agent"]["typesafe_key_set"] = Value::Bool(credentials.has_typesafe_key());
    if agent.caller().is_some() {
        agent_access::redact_for_agent(&mut value);
    }
    Ok(Json(value))
}

/// PATCH /api/config — deep-merge the JSON body into the current config and save. Main's token
/// changes only the keys Main may set (ADR 0064).
pub async fn patch_config(
    State(state): State<AppState>,
    agent: crate::routes::RequestCaller,
    Json(patch): Json<Value>,
) -> Result<Json<Value>> {
    if agent.caller().is_some() {
        agent_access::check_agent_patch(&patch)?;
    }
    if patch.get("default_profile_id").is_some() {
        return Err(AppError::Validation(
            "Select the chat model per request".into(),
        ));
    }
    let changes_chat_choice = patch.get("chat_model_choice").is_some();
    let changes_permission_policy = patch
        .get("security")
        .and_then(|security| security.get("permission_policy"))
        .is_some();
    let changes_sandbox = patch
        .get("security")
        .and_then(|security| security.get("sandbox"))
        .is_some();
    // A profile has no model of its own, so a chat choice always names one.
    if let Some(choice) = patch
        .get("chat_model_choice")
        .filter(|choice| !choice.is_null())
    {
        // A blank model would read back as no choice at all, clearing it.
        if choice["model"]
            .as_str()
            .is_none_or(|model| model.trim().is_empty())
        {
            return Err(AppError::Validation("Choose a chat model".into()));
        }
    }
    let config_guard = state.runtime.config_write_lock.lock().await;
    let config_file_guard = state.runtime.lock_config_file().await?;
    // Load the current config from disk, then merge the patch on top.
    let current = AppConfig::load_from_path(&state.config_path)?;
    let mut current_value = serde_json::to_value(&current)
        .map_err(|e| AppError::Validation(format!("serialization error: {e}")))?;
    json_merge(&mut current_value, patch);

    // Validate by deserializing into AppConfig before saving.
    let mut updated: AppConfig = serde_json::from_value(current_value)
        .map_err(|e| AppError::Validation(format!("invalid config: {e}")))?;
    let credentials = CredentialsConfig::load_from_path(&state.credentials_path)?;
    if changes_chat_choice {
        let profiles = super::providers::available_profiles(&updated, &credentials);
        if let Some(choice) = updated.chat_model_choice.as_mut() {
            if !profiles
                .iter()
                .any(|profile| profile.id == choice.profile_id)
            {
                return Err(AppError::Validation("Chat profile no longer exists".into()));
            }
            choice.model = choice.model.trim().to_owned();
            if choice.model.is_empty() || choice.model.len() > 512 {
                return Err(AppError::Validation(
                    "Chat model must contain 1 to 512 bytes".into(),
                ));
            }
        }
    }
    updated.auto_compaction.validate()?;
    updated.compaction.validate()?;
    updated.limits.validate()?;
    updated.save_to_path(&state.config_path)?;
    state.runtime.safety().set_limits(updated.limits.clone());
    if changes_permission_policy {
        let mut live = (*state.config()).clone();
        live.security.permission_policy = updated.security.permission_policy;
        state
            .runtime
            .set_permission_policy(updated.security.permission_policy);
        state.runtime.update_config(Arc::new(live));
    }
    if changes_sandbox {
        let mut live = (*state.config()).clone();
        live.security.sandbox = updated.security.sandbox;
        state.runtime.set_sandbox(updated.security.sandbox);
        state.runtime.update_config(Arc::new(live));
    }
    // With no model chosen nothing could start the engine, so a first choice starts it.
    let reload = execution_runtime_reload_required_from_config(&current, &updated)
        || (changes_chat_choice && state.engine_opt().is_none());
    if !reload && (changes_chat_choice || current.dreaming != updated.dreaming) {
        let mut live = (*state.config()).clone();
        if changes_chat_choice {
            live.chat_model_choice = updated.chat_model_choice.clone();
        }
        live.dreaming = updated.dreaming.clone();
        state.runtime.update_config(Arc::new(live));
    }
    if current.spaces != updated.spaces {
        // Under the config lock, so two patches switch Spaces in the order they were saved.
        state.runtime.switch_spaces(&updated.spaces).await;
    }
    drop(config_file_guard);
    drop(config_guard);
    if reload {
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

    config_response(&updated, credentials, &agent)
}

/// Serialize credentials with all secret-valued fields replaced by `REDACTED`.
/// This prevents raw API keys and tokens from leaking through the GET endpoint.
///
/// Top-level secret fields masked: `openai_api_key`, `anthropic_api_key`, `brave_api_key`,
/// `typesafe_api_key`, `gemini_api_key`, `api_secret`.
///
/// Nested `profiles` secrets masked: each `ProfileSecrets` entry may contain
/// `api_key`, `access_token`, and `refresh_token` — all masked here.
/// (`token_expires_at` is a timestamp integer, not a secret, so it is left unmasked.)
///
/// Nested `telegram_bot_tokens` secrets masked: every per-bot token string is masked here.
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
        // Mask per-bot Telegram tokens inside `telegram_bot_tokens: HashMap<String, String>`.
        if let Some(serde_json::Value::Object(ref mut tokens_map)) =
            map.get_mut("telegram_bot_tokens")
        {
            for value in tokens_map.values_mut() {
                if !value.is_null() {
                    *value = serde_json::Value::String(REDACTED.to_owned());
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
    let config_guard = state.runtime.config_write_lock.lock().await;
    let config_file_guard = state.runtime.lock_config_file().await?;
    let current = CredentialsConfig::load_from_path(&state.credentials_path)?;
    let mut current_value = serde_json::to_value(&current)
        .map_err(|e| AppError::Validation(format!("serialization error: {e}")))?;

    let mut patch = strip_redacted(patch);
    // The operator's API secret is not the API's to change (ADR 0063).
    if let Value::Object(fields) = &mut patch {
        fields.remove("api_secret");
    }
    json_merge(&mut current_value, patch);

    let updated: CredentialsConfig = serde_json::from_value(current_value)
        .map_err(|e| AppError::Validation(format!("invalid credentials: {e}")))?;
    let config = AppConfig::load_from_path(&state.config_path)?;
    tracing::info!(
        path = %state.credentials_path.display(),
        "saving credentials to disk"
    );
    updated.save_to_path(&state.credentials_path)?;
    if current.typesafe_api_key != updated.typesafe_api_key {
        crate::provider_connections::clear_typesafe(&config.data_dir).await;
    }
    drop(config_file_guard);
    drop(config_guard);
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

fn execution_runtime_reload_required_from_config(current: &AppConfig, updated: &AppConfig) -> bool {
    current.compaction != updated.compaction
        || current.agent.max_context_tokens != updated.agent.max_context_tokens
        || current.agent.tool_evaluation != updated.agent.tool_evaluation
        || current.agent.jev != updated.agent.jev
        || current.agent.thinking_level != updated.agent.thinking_level
        || current.agent.acknowledge_tool_work != updated.agent.acknowledge_tool_work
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
}

pub async fn typesafe_connection(
    State(state): State<AppState>,
) -> Result<Json<Option<crate::provider_connections::ConnectionCheck>>> {
    let config = AppConfig::load_from_path(&state.config_path)?;
    let credentials =
        CredentialsConfig::load_from_path(&state.credentials_path)?.with_env_fallbacks();
    Ok(Json(
        crate::provider_connections::read_typesafe(
            &config.data_dir,
            credentials.typesafe_api_key.as_deref(),
        )
        .await,
    ))
}

pub async fn test_typesafe_connection(
    State(state): State<AppState>,
) -> Result<Json<crate::provider_connections::ConnectionCheck>> {
    let config = AppConfig::load_from_path(&state.config_path)?;
    Ok(Json(
        crate::provider_connections::test_typesafe(&config.data_dir, &state.credentials_path)
            .await?,
    ))
}
