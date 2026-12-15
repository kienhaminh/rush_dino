use axum::{
    extract::{Path, State},
    Json,
};
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    Result,
};
use serde::Deserialize;

use crate::provider_profiles::{self, UpdateProfileRequest};
use crate::state::AppState;

pub use rushdino_common::config::NewProfile as CreateProfileRequest;

#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ApiProvider {
    OpenAI,
    OpenRouter,
    Anthropic,
    Antigravity,
    OpenCode,
    Vercel,
}

impl From<ApiProvider> for Provider {
    fn from(value: ApiProvider) -> Self {
        match value {
            ApiProvider::OpenAI => Self::OpenAI,
            ApiProvider::OpenRouter => Self::OpenRouter,
            ApiProvider::Anthropic => Self::Anthropic,
            ApiProvider::Antigravity => Self::Antigravity,
            ApiProvider::OpenCode => Self::OpenCode,
            ApiProvider::Vercel => Self::Vercel,
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ApiAuthMethod {
    ApiKey,
    OAuth,
    Cli,
}

impl From<ApiAuthMethod> for AuthMethod {
    fn from(value: ApiAuthMethod) -> Self {
        match value {
            ApiAuthMethod::ApiKey => Self::ApiKey,
            ApiAuthMethod::OAuth => Self::OAuth,
            ApiAuthMethod::Cli => Self::Cli,
        }
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CreateProfileBody {
    pub name: String,
    pub provider_kind: ApiProvider,
    pub auth_method: ApiAuthMethod,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
}

impl From<CreateProfileBody> for CreateProfileRequest {
    fn from(body: CreateProfileBody) -> Self {
        Self {
            name: body.name,
            provider_kind: body.provider_kind.into(),
            auth_method: body.auth_method.into(),
            base_url: body.base_url,
            api_key: body.api_key,
        }
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct UpdateProfileBody {
    pub name: String,
    pub auth_method: ApiAuthMethod,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
}

impl From<UpdateProfileBody> for UpdateProfileRequest {
    fn from(body: UpdateProfileBody) -> Self {
        Self {
            name: body.name,
            auth_method: body.auth_method.into(),
            base_url: body.base_url,
            api_key: body.api_key,
        }
    }
}

pub async fn list_profiles(State(state): State<AppState>) -> Result<Json<Vec<ProviderProfile>>> {
    let config = state.config();
    let credentials = state.config_store().load_credentials_cached()?;
    let mut profiles = provider_profiles::list_profiles(&config, &credentials);
    let probe = state.runtime.local_cli_cache().probe(&config.local_clis);
    let included = crate::provider_runtime::accounts::ProviderAccounts::all(&config)
        .filter(|accounts| accounts.offer_cli(&credentials))
        .map(|accounts| accounts.cli.id);
    let statuses = state
        .runtime
        .cli_providers()
        .statuses(&probe, false, included)
        .await;
    profiles.extend(crate::cli_providers::virtual_cli_profiles(&statuses));
    Ok(Json(profiles))
}

pub async fn create_profile(
    State(state): State<AppState>,
    Json(payload): Json<CreateProfileBody>,
) -> Result<Json<ProviderProfile>> {
    tracing::info!("POST /api/profiles - creating profile: {}", payload.name);
    Ok(Json(
        provider_profiles::create_profile(&state, payload.into()).await?,
    ))
}

pub async fn update_profile(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(payload): Json<UpdateProfileBody>,
) -> Result<Json<ProviderProfile>> {
    Ok(Json(
        provider_profiles::update_profile(&state, &id, payload.into()).await?,
    ))
}

pub async fn delete_profile(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    provider_profiles::delete_profile(&state, &id).await?;
    Ok(Json(serde_json::json!({ "status": "deleted" })))
}
