pub mod cli_setup;
pub mod openrouter_oauth;
mod profiles;
pub mod subscription_oauth;

use axum::{
    extract::{Path, Query, State},
    http::HeaderValue,
    response::{IntoResponse, Response},
    Json,
};
use rushdino_common::{config::ProviderProfile, AppError, Result};
use rushdino_providers::types::ModelInfo;
use serde::Deserialize;

use crate::cli_providers::CliProviderStatus;
use crate::local_cli::LocalCliProbe;
use crate::provider_profiles::{build_catalog_models, MODEL_SOURCE_HEADER, REMOTE_VERIFIED_HEADER};
use crate::provider_runtime::subscriptions;
use crate::state::AppState;

pub use profiles::{
    create_profile, delete_profile, list_profiles, update_profile, CreateProfileBody,
    UpdateProfileBody,
};
pub use subscription_oauth::{
    connect_profile_oauth_complete, connect_profile_oauth_start, connect_profile_oauth_status,
};

pub async fn list_cli_providers(State(state): State<AppState>) -> Json<Vec<CliProviderStatus>> {
    let config = state.config();
    let probe = state.runtime.local_cli_cache().probe(&config.local_clis);
    Json(state.runtime.cli_providers().cached_or_probe(&probe).await)
}

pub async fn refresh_cli_providers(
    State(state): State<AppState>,
) -> Result<Json<Vec<CliProviderStatus>>> {
    let config = state.config();
    let probe = LocalCliProbe::from_config(&config.local_clis);
    let statuses = state.runtime.cli_providers().force_refresh(&probe).await;
    if let Err(error) = subscriptions::force_refresh_cli_quotas(&state.runtime).await {
        tracing::warn!(%error, "CLI subscription quota refresh failed");
    }
    Ok(Json(statuses))
}

#[derive(Debug, Deserialize)]
pub struct ListModelsQuery {
    #[serde(default)]
    refresh: bool,
}

pub async fn list_provider_models(
    State(state): State<AppState>,
    Path(profile_id): Path<String>,
    Query(query): Query<ListModelsQuery>,
) -> Result<Response> {
    let config = state.config();
    if rushdino_common::config::is_cli_profile_id(&profile_id) {
        let probe = state.runtime.local_cli_cache().probe(&config.local_clis);
        let statuses = if query.refresh {
            state.runtime.cli_providers().force_refresh(&probe).await
        } else {
            state.runtime.cli_providers().cached_or_probe(&probe).await
        };
        let (profile, models) = crate::cli_providers::cli_profile_models(&statuses, &profile_id)
            .ok_or_else(|| AppError::Validation(format!("Profile not found: {profile_id}")))?;
        return Ok(catalog_response(models, "cli_discovery", &profile));
    }
    let profile = config
        .profiles
        .iter()
        .find(|p| p.id == profile_id)
        .cloned()
        .ok_or_else(|| AppError::Validation(format!("Profile not found: {profile_id}")))?;
    if let Some(result) = state.catalogs().models(&profile, query.refresh).await? {
        return Ok(catalog_response(result.models, result.source, &profile));
    }
    let models = rushdino_providers::catalog::get_static_models(profile.provider_kind.clone());
    Ok(catalog_response(models, "static_catalog", &profile))
}

fn catalog_response(
    models: Vec<ModelInfo>,
    source: &'static str,
    profile: &ProviderProfile,
) -> Response {
    let models = build_catalog_models(profile, models);
    let mut response = Json(models).into_response();
    response.headers_mut().insert(
        MODEL_SOURCE_HEADER.clone(),
        HeaderValue::from_static(source),
    );
    response.headers_mut().insert(
        REMOTE_VERIFIED_HEADER.clone(),
        HeaderValue::from_static("false"),
    );
    response
}

#[cfg(test)]
#[path = "providers_tests.rs"]
mod tests;
