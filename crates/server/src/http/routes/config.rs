//! Hot-reloading config, redacted credentials, provider profiles, and cached live model catalog.
use axum::{
    Json,
    extract::{Path, Query, State},
    response::IntoResponse,
};
use rushdino_agent::provider::types::ThinkingLevel;
use rushdino_common::{
    AppConfig, AppError, CredentialsConfig, Result,
    config::{
        AuthMethod, ChatModelChoice, Provider as ProviderKind, ProviderProfile, REDACTED_SECRET,
    },
    server_lifetime::home_id,
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::state::{AppState, provider::default_model_for};

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ModelsQuery {
    #[serde(default)]
    pub refresh: bool,
}

#[derive(Debug, Deserialize)]
pub(crate) struct UpsertProfileRequest {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    pub provider_kind: ProviderKind,
    #[serde(default)]
    pub auth_method: Option<AuthMethod>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub default_model: Option<String>,
}

pub(crate) async fn get(State(state): State<AppState>) -> Result<impl IntoResponse> {
    let config = state.providers.config();
    let identity = home_id(&config.data_dir)?;
    let body = serde_json::to_value(&config).unwrap_or_else(|_| json!({}));
    Ok(([("x-rushdino-home-id", identity)], Json(body)))
}

pub(crate) async fn patch(
    State(state): State<AppState>,
    Json(payload): Json<Value>,
) -> Result<Json<Value>> {
    let obj = payload
        .as_object()
        .ok_or_else(|| AppError::Validation("config patch must be a JSON object".into()))?;
    let updated = state
        .providers
        .update_config(|cfg| apply_config_patch(cfg, obj))?;
    Ok(Json(
        serde_json::to_value(&updated).unwrap_or_else(|_| json!({})),
    ))
}

pub(crate) async fn credentials(State(state): State<AppState>) -> Json<Value> {
    Json(redacted_credentials_json(&state.providers.credentials()))
}

pub(crate) async fn patch_credentials(
    State(state): State<AppState>,
    Json(payload): Json<Value>,
) -> Result<Json<Value>> {
    let obj = payload
        .as_object()
        .ok_or_else(|| AppError::Validation("credentials patch must be a JSON object".into()))?;
    let updated = state
        .providers
        .update_credentials(|creds| apply_credentials_patch(creds, obj))?;
    Ok(Json(redacted_credentials_json(&updated)))
}

pub(crate) async fn profiles(State(state): State<AppState>) -> Json<Value> {
    let config = state.providers.config();
    let items: Vec<Value> = config
        .profiles
        .iter()
        .map(|profile| profile_json(&state, &config, profile))
        .collect();
    Json(Value::Array(items))
}

pub(crate) async fn create_profile(
    State(state): State<AppState>,
    Json(payload): Json<UpsertProfileRequest>,
) -> Result<Json<Value>> {
    let name = payload.name.trim();
    if name.is_empty() {
        return Err(AppError::Validation(
            "profile name must not be empty".into(),
        ));
    }
    let id = payload
        .id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            format!(
                "{}-{}",
                provider_slug(&payload.provider_kind),
                &Uuid::new_v4().simple().to_string()[..8]
            )
        });
    let auth_method = payload.auth_method.unwrap_or(match payload.provider_kind {
        ProviderKind::OpenAI => AuthMethod::OAuth,
        _ => AuthMethod::ApiKey,
    });
    let base_url = payload
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let profile = ProviderProfile {
        id,
        name: name.to_owned(),
        provider_kind: payload.provider_kind,
        auth_method,
        base_url,
    };
    let key_patch = payload.api_key.map(|k| {
        let trimmed = k.trim();
        (!trimmed.is_empty() && trimmed != REDACTED_SECRET).then(|| trimmed.to_owned())
    });
    let saved = state
        .providers
        .upsert_profile(profile, key_patch, payload.default_model)?;
    let config = state.providers.config();
    Ok(Json(profile_json(&state, &config, &saved)))
}

pub(crate) async fn delete_profile(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    state.providers.delete_profile(&id)?;
    Ok(Json(json!({ "id": id, "deleted": true })))
}

pub(crate) async fn models(
    Path(profile_id): Path<String>,
    State(state): State<AppState>,
    Query(query): Query<ModelsQuery>,
) -> Result<Json<Value>> {
    let list = state
        .providers
        .list_models(&profile_id, query.refresh)
        .await?;
    Ok(Json(
        serde_json::to_value(list).unwrap_or_else(|_| json!([])),
    ))
}

fn apply_config_patch(cfg: &mut AppConfig, obj: &serde_json::Map<String, Value>) -> Result<()> {
    if let Some(choice_val) = obj.get("chat_model_choice") {
        cfg.chat_model_choice = parse_model_choice(cfg, "chat_model_choice", choice_val)?;
    }
    if let Some(choice_val) = obj.get("dream_model_choice") {
        cfg.dream_model_choice = parse_model_choice(cfg, "dream_model_choice", choice_val)?;
    }
    let level_val = obj
        .get("thinking_level")
        .or_else(|| obj.get("agent").and_then(|a| a.get("thinking_level")));
    if let Some(level_val) = level_val {
        if level_val.is_null() {
            cfg.agent.thinking_level = None;
        } else if let Some(raw) = level_val.as_str() {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                cfg.agent.thinking_level = None;
            } else {
                let parsed: ThinkingLevel = trimmed.parse()?;
                cfg.agent.thinking_level = Some(parsed.as_str().to_owned());
            }
        } else {
            return Err(AppError::Validation(
                "thinking_level must be a string or null".into(),
            ));
        }
    }
    Ok(())
}

fn parse_model_choice(
    cfg: &AppConfig,
    field: &str,
    choice_val: &Value,
) -> Result<Option<ChatModelChoice>> {
    if choice_val.is_null() {
        return Ok(None);
    }
    let choice: ChatModelChoice = serde_json::from_value(choice_val.clone())
        .map_err(|e| AppError::Validation(format!("invalid {field}: {e}")))?;
    if !cfg.profiles.iter().any(|p| p.id == choice.profile_id) {
        return Err(AppError::NotFound(format!(
            "profile '{}' not found",
            choice.profile_id
        )));
    }
    if choice.model.trim().is_empty() {
        return Err(AppError::Validation(format!(
            "{field}.model must not be empty"
        )));
    }
    Ok(Some(ChatModelChoice {
        profile_id: choice.profile_id,
        model: choice.model.trim().to_owned(),
    }))
}

fn apply_credentials_patch(
    creds: &mut CredentialsConfig,
    obj: &serde_json::Map<String, Value>,
) -> Result<()> {
    // Never allow overwriting the operator HMAC `api_secret` through HTTP.
    if let Some(profiles) = obj.get("profiles").and_then(Value::as_object) {
        for (profile_id, val) in profiles {
            if val.is_null() {
                creds.profiles.remove(profile_id);
                continue;
            }
            let Some(fields) = val.as_object() else {
                return Err(AppError::Validation(format!(
                    "credentials.profiles.{profile_id} must be an object or null"
                )));
            };
            let entry = creds.profiles.entry(profile_id.clone()).or_default();
            if let Some(key_val) = fields.get("api_key") {
                patch_secret_field(&mut entry.api_key, key_val);
            }
        }
    }
    for (field, target) in [
        ("tinyfish_api_key", &mut creds.tinyfish_api_key),
        ("typesafe_api_key", &mut creds.typesafe_api_key),
        ("gemini_api_key", &mut creds.gemini_api_key),
        (
            "openai_decisions_api_key",
            &mut creds.openai_decisions_api_key,
        ),
    ] {
        if let Some(val) = obj.get(field) {
            patch_secret_field(target, val);
        }
    }
    Ok(())
}

fn patch_secret_field(target: &mut Option<String>, val: &Value) {
    if val.is_null() {
        *target = None;
    } else if let Some(raw) = val.as_str() {
        let trimmed = raw.trim();
        if trimmed == REDACTED_SECRET {
            return;
        }
        *target = (!trimmed.is_empty()).then(|| trimmed.to_owned());
    }
}

fn redacted_credentials_json(creds: &CredentialsConfig) -> Value {
    let mut redacted = creds.clone();
    if redacted.api_secret.is_some() {
        redacted.api_secret = Some(REDACTED_SECRET.to_owned());
    }
    for opt in [
        &mut redacted.tinyfish_api_key,
        &mut redacted.typesafe_api_key,
        &mut redacted.gemini_api_key,
        &mut redacted.openai_decisions_api_key,
    ] {
        if opt.is_some() {
            *opt = Some(REDACTED_SECRET.to_owned());
        }
    }
    for secrets in redacted.profiles.values_mut() {
        if secrets.api_key.is_some() {
            secrets.api_key = Some(REDACTED_SECRET.to_owned());
        }
        if secrets.access_token.is_some() {
            secrets.access_token = Some(REDACTED_SECRET.to_owned());
        }
        if secrets.refresh_token.is_some() {
            secrets.refresh_token = Some(REDACTED_SECRET.to_owned());
        }
    }
    serde_json::to_value(redacted).unwrap_or_else(|_| json!({}))
}

fn profile_json(state: &AppState, config: &AppConfig, profile: &ProviderProfile) -> Value {
    let model = config
        .chat_model_choice
        .as_ref()
        .filter(|c| c.profile_id == profile.id)
        .map(|c| c.model.clone())
        .unwrap_or_else(|| default_model_for(&profile.provider_kind));
    json!({
        "id": profile.id,
        "name": profile.name,
        "provider_kind": profile.provider_kind,
        "auth_method": profile.auth_method,
        "base_url": profile.base_url,
        "default_model": model,
        "connected": state.providers.has_credentials(profile),
    })
}

fn provider_slug(kind: &ProviderKind) -> &'static str {
    match kind {
        ProviderKind::OpenAI => "openai",
        ProviderKind::Anthropic => "anthropic",
        ProviderKind::OpenRouter => "openrouter",
        ProviderKind::Vercel => "vercel",
        ProviderKind::OpenCode => "opencode",
        ProviderKind::Antigravity => "antigravity",
    }
}
