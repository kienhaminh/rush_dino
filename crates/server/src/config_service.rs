//! Config and credentials domain operations: loading, redaction, deep-merge patching, validation,
//! and runtime reload triggers (`ConfigStore::lock_write`).

use std::sync::Arc;

use serde_json::Value;

use rushdino_common::{config::REDACTED_SECRET, AppConfig, AppError, CredentialsConfig, Result};

use crate::state::AppState;

pub(crate) fn read_config(state: &AppState) -> Result<Value> {
    let config = state.config_store().load_config()?;
    let credentials = state.config_store().load_credentials()?;
    config_response(&config, credentials)
}

pub(crate) async fn patch_config(state: &AppState, patch: Value) -> Result<Value> {
    if patch.get("default_profile_id").is_some() {
        return Err(AppError::Validation(
            "Select the chat model per request".into(),
        ));
    }
    let changes_chat_choice = patch.get("chat_model_choice").is_some();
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
    let guard = state.config_store().lock_write().await?;
    // Load the current config from disk, then merge the patch on top.
    let current = guard.load_config()?;
    let mut current_value = serde_json::to_value(&current)
        .map_err(|e| AppError::Validation(format!("serialization error: {e}")))?;
    json_merge(&mut current_value, patch);

    // Validate by deserializing into AppConfig before saving.
    let mut updated: AppConfig = serde_json::from_value(current_value)
        .map_err(|e| AppError::Validation(format!("invalid config: {e}")))?;
    let credentials = guard.load_credentials()?;
    if changes_chat_choice {
        if let Some(choice) = updated.chat_model_choice.as_mut() {
            choice.model = choice.model.trim().to_owned();
            if choice.model.is_empty() || choice.model.len() > 512 {
                return Err(AppError::Validation(
                    "Chat model must contain 1 to 512 bytes".into(),
                ));
            }
            if rushdino_common::config::is_cli_profile_id(&choice.profile_id) {
                let probe = state.runtime.local_cli_cache().probe(&updated.local_clis);
                let Some((_profile, models)) = state
                    .runtime
                    .cli_providers()
                    .profile_models(&probe, &choice.profile_id, false)
                    .await
                else {
                    return Err(AppError::Validation("Chat profile no longer exists".into()));
                };
                if !models.is_empty() && !models.iter().any(|m| m.id == choice.model) {
                    return Err(AppError::Validation(format!(
                        "Model '{}' is unavailable for this provider",
                        choice.model
                    )));
                }
            } else {
                let Some(profile) = updated
                    .profiles
                    .iter()
                    .find(|profile| profile.id == choice.profile_id)
                else {
                    return Err(AppError::Validation("Chat profile no longer exists".into()));
                };
                if !rushdino_providers::catalog::is_choosable(&profile.provider_kind, &choice.model)
                    && !profile.is_test_mock()
                {
                    return Err(AppError::Validation(format!(
                        "Model '{}' is unavailable for this provider",
                        choice.model
                    )));
                }
            }
        }
    }
    updated.auto_compaction.validate()?;
    updated.compaction.validate()?;
    updated.limits.validate()?;
    rushdino_agent::safety::validate_notification_policy(&updated.notifications)?;
    guard.save_config(&updated)?;
    state.runtime.safety().set_limits(updated.limits.clone());
    state
        .runtime
        .safety()
        .set_notifications(updated.notifications.clone());
    let reload = execution_runtime_reload_required_from_config(&current, &updated)
        || current.chat_model_choice != updated.chat_model_choice
        || (changes_chat_choice && state.engine_opt().is_none());
    state.runtime.update_config(Arc::new(updated.clone()));
    state.runtime.sync_thinking_level(&updated);
    drop(guard);
    if reload {
        crate::refresh_engine_provider(state).await?;
    }
    if mcp_reload_required(&current, &updated) {
        if let Some(engine) = state.engine_opt() {
            state
                .mcp_manager
                .reconcile_and_register(&updated.mcp_servers, engine.tool_registry.clone());
        } else {
            // No engine yet — just reconcile so status is updated
            state.mcp_manager.reconcile(&updated.mcp_servers);
        }
    }

    config_response(&updated, credentials)
}

/// Rebuilds the runtime from config.toml and credentials.toml as they are on disk now, and
/// says whether Main can chat afterwards.
pub(crate) async fn reload_from_disk(state: &AppState) -> Result<Value> {
    crate::refresh_engine_provider(state).await?;
    state
        .telegram
        .reload_tokens(&state.config_store().load_credentials()?);
    let runtime = state.runtime_status();
    Ok(serde_json::json!({
        "chatReady": runtime.chat_ready,
        "runtimeUnavailableError": runtime.unavailable_error,
    }))
}

pub(crate) async fn set_thinking_level(
    state: &AppState,
    level: rushdino_providers::types::ThinkingLevel,
) -> Result<rushdino_providers::types::ThinkingLevel> {
    let guard = state.config_store().lock_write().await?;
    let mut config = guard.load_config()?;
    config.agent.thinking_level = Some(level.as_str().to_owned());
    guard.save_config(&config)?;
    state.runtime.sync_thinking_level(&config);
    state.runtime.update_config(Arc::new(config));
    drop(guard);
    Ok(level)
}

pub(crate) fn read_credentials(state: &AppState) -> Result<Value> {
    let creds = state.config_store().load_credentials()?;
    Ok(creds.masked_json())
}

pub(crate) async fn patch_credentials(state: &AppState, patch: Value) -> Result<Value> {
    let guard = state.config_store().lock_write().await?;
    let current = guard.load_credentials()?;
    let mut current_value = serde_json::to_value(&current)
        .map_err(|e| AppError::Validation(format!("serialization error: {e}")))?;

    let mut patch = strip_redacted(patch);
    // The operator's API secret is not the API's to change (ADR 0063), and connector
    // sign-ins change only through the connector routes.
    if let Value::Object(fields) = &mut patch {
        fields.remove("api_secret");
        fields.remove("mcp_oauth");
        fields.remove("mcp_oauth_clients");
    }
    json_merge(&mut current_value, patch);

    let updated: CredentialsConfig = serde_json::from_value(current_value)
        .map_err(|e| AppError::Validation(format!("invalid credentials: {e}")))?;
    tracing::info!(
        path = %guard.credentials_path().display(),
        "saving credentials to disk"
    );
    guard.save_credentials(&updated)?;
    state.runtime.update_redactor(&updated);
    state.telegram.reload_tokens(&updated);
    drop(guard);
    if execution_runtime_reload_required_from_credentials(&current, &updated) {
        crate::refresh_engine_provider(state).await?;
    }

    Ok(updated.masked_json())
}

/// The saved config plus `agent.typesafe_key_set` (including `TYPESAFE_API_KEY`).
fn config_response(config: &AppConfig, credentials: CredentialsConfig) -> Result<Value> {
    let credentials = credentials.with_env_fallbacks();
    let mut value = serde_json::to_value(config)
        .map_err(|e| AppError::Validation(format!("serialization error: {e}")))?;
    value["agent"]["typesafe_key_set"] = Value::Bool(credentials.has_typesafe_key());
    Ok(value)
}

/// Strips `REDACTED_SECRET` fields recursively; preserves explicit `null` values for clearing.
fn strip_redacted(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let filtered = map
                .into_iter()
                .filter_map(|(k, v)| {
                    if matches!(&v, Value::String(s) if s == REDACTED_SECRET) {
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
        || current.agent.memory_jev != updated.agent.memory_jev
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
        || current.profiles != updated.profiles
        || current.tinyfish_api_key != updated.tinyfish_api_key
        || current.gemini_api_key != updated.gemini_api_key
        || current.openai_decisions_api_key != updated.openai_decisions_api_key
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn non_reload_patch_updates_all_live_config_fields() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        rushdino_common::init::ensure_rushdino_dir_at(home).unwrap();
        let config_path = home.join("config.toml");
        let credentials_path = home.join("credentials.toml");
        let config = AppConfig::load_from_path(&config_path).unwrap();
        let credentials = CredentialsConfig::default();
        credentials.save_to_path(&credentials_path).unwrap();
        let pool = Arc::new(
            rushdino_common::test_db::file_pool(&home.join("data.db"))
                .await
                .unwrap(),
        );
        let (_app, state) = crate::build_app_with_state(
            Arc::new(config),
            Arc::new(credentials),
            config_path,
            credentials_path,
            pool,
        )
        .await
        .unwrap();

        patch_config(
            &state,
            serde_json::json!({
                "tracing": { "retention_days": 14 },
                "limits": { "consecutive_failures_before_pause": 7 }
            }),
        )
        .await
        .unwrap();

        let live = state.config();
        assert_eq!(live.tracing.retention_days, 14);
        assert_eq!(live.limits.consecutive_failures_before_pause, 7);
    }
}
