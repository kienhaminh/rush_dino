use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};

use rushdino_agent::experiments::{
    unknown_reference, Experiment, ExperimentView, VariantModel, VariantRequest, VariantSaved,
    VariantView,
};
use rushdino_common::{AppConfig, AppError, Result};

use super::providers::load_profile_catalog;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct CreateExperimentRequest {
    pub name: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Serialize)]
pub struct ExperimentsResponse {
    pub items: Vec<Experiment>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveVariantRequest {
    pub name: Option<String>,
    #[serde(default)]
    pub spec: VariantRequest,
}

pub async fn list_experiments(State(state): State<AppState>) -> Result<Json<ExperimentsResponse>> {
    let items = state.engine()?.experiments().list_experiments().await?;
    Ok(Json(ExperimentsResponse { items }))
}

pub async fn create_experiment(
    State(state): State<AppState>,
    Json(payload): Json<CreateExperimentRequest>,
) -> Result<(StatusCode, Json<Experiment>)> {
    let name = payload.name.trim();
    if name.is_empty() {
        return Err(AppError::Validation(
            "experiment name is required".to_owned(),
        ));
    }
    let experiment = state
        .engine()?
        .experiments()
        .create_experiment(name, payload.description.trim())
        .await?;
    Ok((StatusCode::CREATED, Json(experiment)))
}

pub async fn get_experiment(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<ExperimentView>> {
    Ok(Json(state.engine()?.experiment_view(&id).await?))
}

pub async fn archive_experiment(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Experiment>> {
    Ok(Json(state.engine()?.discard_experiment(&id).await?))
}

/// Stops the Experiment's running and queued Trials; finished ones keep their results.
pub async fn stop_trials(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<StatusCode> {
    let engine = state.engine()?;
    engine.experiments().experiment(&id).await?;
    engine.stop_trials(&id, rushdino_agent::TRIAL_STOPPED).await;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn create_variant(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<SaveVariantRequest>,
) -> Result<(StatusCode, Json<VariantSaved>)> {
    let model = resolve_model(&state, &payload.spec)?;
    let saved = state
        .engine()?
        .save_variant(&id, payload.name, model, payload.spec, None)
        .await?;
    let status = if saved.created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(saved)))
}

/// Replaces an unused Variant; the edited content gets its own id.
pub async fn update_variant(
    Path((id, variant_id)): Path<(String, String)>,
    State(state): State<AppState>,
    Json(payload): Json<SaveVariantRequest>,
) -> Result<Json<VariantSaved>> {
    let model = resolve_model(&state, &payload.spec)?;
    Ok(Json(
        state
            .engine()?
            .save_variant(&id, payload.name, model, payload.spec, Some(&variant_id))
            .await?,
    ))
}

pub async fn archive_variant(
    Path((id, variant_id)): Path<(String, String)>,
    State(state): State<AppState>,
) -> Result<Json<VariantView>> {
    Ok(Json(
        state
            .engine()?
            .experiments()
            .archive_variant(&id, &variant_id)
            .await?,
    ))
}

/// The profile must exist; the model must be the one chosen for chat on it or in its catalog.
pub(super) fn resolve_model(state: &AppState, spec: &VariantRequest) -> Result<VariantModel> {
    let config = AppConfig::load_from_path(&state.config_path)?;
    let profile_id = spec
        .profile_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .or_else(|| state.runtime_status().effective_profile_id)
        .ok_or_else(|| AppError::Validation("variant profileId is required".to_owned()))?;
    let (profile, catalog) = load_profile_catalog(&config, &profile_id)
        .map_err(|_| unknown_reference("profile", std::slice::from_ref(&profile_id)))?;
    let model = spec
        .model
        .as_deref()
        .map(str::trim)
        .filter(|model| !model.is_empty())
        .or_else(|| config.chat_model_for(&profile.id))
        .ok_or_else(|| AppError::Validation("variant model is required".to_owned()))?
        .to_owned();
    if config.chat_model_for(&profile.id) != Some(model.as_str())
        && !crate::provider_runtime::accepts_unlisted_models(&profile)
        && !catalog.iter().any(|info| info.id == model)
    {
        return Err(unknown_reference("model", &[model]));
    }
    Ok(VariantModel {
        profile_id: profile.id,
        model,
    })
}
