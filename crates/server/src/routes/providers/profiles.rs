use axum::{
    extract::{Path, State},
    Json,
};
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, AppError, CredentialsConfig, Result,
};
use serde::Deserialize;

use crate::provider_profiles::{available_profiles, sync_openrouter_profile, validate_base_url};
use crate::state::AppState;

pub use rushdino_common::config::NewProfile as CreateProfileRequest;

#[derive(Debug, Deserialize)]
pub struct UpdateProfileRequest {
    pub name: String,
    pub auth_method: AuthMethod,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
}

pub async fn list_profiles(State(state): State<AppState>) -> Result<Json<Vec<ProviderProfile>>> {
    let config = AppConfig::load_from_path(&state.config_path)?;
    let credentials = CredentialsConfig::load_from_path(&state.credentials_path)?;
    Ok(Json(available_profiles(&config, &credentials)))
}

pub async fn create_profile(
    State(state): State<AppState>,
    Json(payload): Json<CreateProfileRequest>,
) -> Result<Json<ProviderProfile>> {
    tracing::info!("POST /api/profiles - creating profile: {}", payload.name);
    validate_create_profile_request(&payload)?;
    let config_guard = state.runtime.config_write_lock.lock().await;
    let config_file_guard = state.runtime.lock_config_file().await?;
    let mut config = AppConfig::load_from_path(&state.config_path)?;
    let mut credentials = CredentialsConfig::load_from_path(&state.credentials_path)?;

    let profile = payload.add_to(
        uuid::Uuid::new_v4().to_string(),
        &mut config,
        &mut credentials,
    );

    validate_base_url(&profile)?;

    // Explicitly adding the first OpenAI connection also admits custom endpoints to Main.
    if profile.provider_kind == Provider::OpenAI
        && config.chat_model_choice.is_none()
        && !config
            .profiles
            .iter()
            .any(|other| other.id != profile.id && other.provider_kind == Provider::OpenAI)
    {
        config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
            profile_id: profile.id.clone(),
            model: crate::provider_runtime::DEFAULT_MAIN_MODEL.to_owned(),
        });
    }

    config.save_to_path(&state.config_path)?;
    credentials.save_to_path(&state.credentials_path)?;
    drop(config_file_guard);
    drop(config_guard);

    // Refresh engine with new config
    let _ = crate::refresh_engine_provider(&state).await;

    sync_openrouter_profile(&state, &profile);

    Ok(Json(profile))
}

pub(super) fn validate_create_profile_request(payload: &CreateProfileRequest) -> Result<()> {
    payload.validate()
}

pub async fn update_profile(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(payload): Json<UpdateProfileRequest>,
) -> Result<Json<ProviderProfile>> {
    let config_guard = state.runtime.config_write_lock.lock().await;
    let config_file_guard = state.runtime.lock_config_file().await?;
    let mut config = AppConfig::load_from_path(&state.config_path)?;
    let mut credentials = CredentialsConfig::load_from_path(&state.credentials_path)?;

    let profile = config
        .profiles
        .iter_mut()
        .find(|p| p.id == id)
        .ok_or_else(|| AppError::Validation(format!("Profile not found: {}", id)))?;

    let key_only = match profile.provider_kind {
        Provider::OpenRouter => Some("OpenRouter"),
        Provider::OpenCode => Some("OpenCode"),
        Provider::Vercel => Some("Vercel AI Gateway"),
        _ => None,
    };
    if let Some(name) = key_only.filter(|_| payload.auth_method != AuthMethod::ApiKey) {
        return Err(AppError::Validation(format!(
            "{name} requires API-key authentication"
        )));
    }

    profile.name = payload.name;
    profile.auth_method = payload.auth_method;
    profile.base_url = payload.base_url;

    if let Some(api_key) = payload.api_key {
        let mut secrets = credentials.profiles.entry(id.clone()).or_default().clone();
        if api_key.is_empty() {
            secrets.api_key = None;
        } else {
            secrets.api_key = Some(api_key);
        }
        credentials.profiles.insert(id.clone(), secrets);
    }

    let updated_profile = profile.clone();

    validate_base_url(&updated_profile)?;

    config.save_to_path(&state.config_path)?;
    credentials.save_to_path(&state.credentials_path)?;
    drop(config_file_guard);
    drop(config_guard);

    // Refresh engine with new config
    let _ = crate::refresh_engine_provider(&state).await;

    crate::provider_connections::clear(&config.data_dir, &updated_profile.id).await;
    sync_openrouter_profile(&state, &updated_profile);

    Ok(Json(updated_profile))
}

pub async fn delete_profile(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let config_guard = state.runtime.config_write_lock.lock().await;
    let config_file_guard = state.runtime.lock_config_file().await?;
    let mut config = AppConfig::load_from_path(&state.config_path)?;
    let mut credentials = CredentialsConfig::load_from_path(&state.credentials_path)?;

    config.fallback_profile_ids.retain(|fid| fid != &id);
    config.profiles.retain(|p| p.id != id);
    if config
        .chat_model_choice
        .as_ref()
        .is_some_and(|choice| choice.profile_id == id)
    {
        config.chat_model_choice = None;
    }
    credentials.profiles.remove(&id);

    config.save_to_path(&state.config_path)?;
    credentials.save_to_path(&state.credentials_path)?;
    drop(config_file_guard);
    drop(config_guard);
    crate::provider_connections::clear(&config.data_dir, &id).await;

    // Refresh engine with new config
    let _ = crate::refresh_engine_provider(&state).await;

    Ok(Json(serde_json::json!({ "status": "deleted" })))
}
