use axum::{
    extract::{Path, State},
    Json,
};
use rushdino_common::{config::ProviderProfile, Result};

use crate::provider_profiles::{
    self, UpdateProfileRequest,
};
use crate::state::AppState;

pub use rushdino_common::config::NewProfile as CreateProfileRequest;

pub async fn list_profiles(State(state): State<AppState>) -> Result<Json<Vec<ProviderProfile>>> {
    let config = state.config();
    let mut profiles = provider_profiles::list_profiles(&state)?;
    let probe = crate::local_cli::LocalCliProbe::from_config(&config.local_clis);
    let statuses = state.runtime.cli_providers().cached_or_probe(&probe).await;
    profiles.extend(crate::cli_providers::virtual_cli_profiles(&statuses, &profiles));
    Ok(Json(profiles))
}

pub async fn create_profile(
    State(state): State<AppState>,
    Json(payload): Json<CreateProfileRequest>,
) -> Result<Json<ProviderProfile>> {
    tracing::info!("POST /api/profiles - creating profile: {}", payload.name);
    Ok(Json(
        provider_profiles::create_profile(&state, payload).await?,
    ))
}

pub async fn update_profile(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(payload): Json<UpdateProfileRequest>,
) -> Result<Json<ProviderProfile>> {
    Ok(Json(
        provider_profiles::update_profile(&state, &id, payload).await?,
    ))
}

pub async fn delete_profile(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    provider_profiles::delete_profile(&state, &id).await?;
    Ok(Json(serde_json::json!({ "status": "deleted" })))
}
