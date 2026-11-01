use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};

use rushdino_agent::experiments::{unknown_reference, Experiment, ExperimentModel, ExperimentView};
use rushdino_common::{AppConfig, AppError, Result};

use super::providers::load_profile_catalog;
use crate::state::AppState;

/// A model to compare; the profile defaults to the effective one, the model to its chat pick.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelRequest {
    pub profile_id: Option<String>,
    pub model: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateExperimentRequest {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub models: Vec<ModelRequest>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetModelsRequest {
    pub models: Vec<ModelRequest>,
}

#[derive(Debug, Serialize)]
pub struct ExperimentsResponse {
    pub items: Vec<Experiment>,
}

pub async fn list_experiments(State(state): State<AppState>) -> Result<Json<ExperimentsResponse>> {
    let items = state.engine()?.experiments().list_experiments().await?;
    Ok(Json(ExperimentsResponse { items }))
}

pub async fn create_experiment(
    State(state): State<AppState>,
    Json(payload): Json<CreateExperimentRequest>,
) -> Result<(StatusCode, Json<ExperimentView>)> {
    let models = resolve_models(&state, &payload.models)?;
    let experiment = state
        .engine()?
        .create_experiment(&payload.name, &payload.description, models)
        .await?;
    Ok((StatusCode::CREATED, Json(experiment)))
}

/// Replaces the models later Trials of the Experiment run.
pub async fn set_models(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<SetModelsRequest>,
) -> Result<Json<ExperimentView>> {
    let models = resolve_models(&state, &payload.models)?;
    Ok(Json(
        state.engine()?.set_experiment_models(&id, models).await?,
    ))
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

fn resolve_models(state: &AppState, requests: &[ModelRequest]) -> Result<Vec<ExperimentModel>> {
    requests
        .iter()
        .map(|request| resolve_model(state, request))
        .collect()
}

/// The profile must exist; the model must be the one chosen for chat on it or in its catalog.
pub(super) fn resolve_model(state: &AppState, spec: &ModelRequest) -> Result<ExperimentModel> {
    let config = AppConfig::load_from_path(&state.config_path)?;
    let profile_id = spec
        .profile_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .or_else(|| state.runtime_status().effective_profile_id)
        .ok_or_else(|| AppError::Validation("model profileId is required".to_owned()))?;
    let (profile, catalog) = load_profile_catalog(&config, &profile_id)
        .map_err(|_| unknown_reference("profile", std::slice::from_ref(&profile_id)))?;
    let model = spec
        .model
        .as_deref()
        .map(str::trim)
        .filter(|model| !model.is_empty())
        .or_else(|| config.chat_model_for(&profile.id))
        .ok_or_else(|| AppError::Validation("model is required".to_owned()))?
        .to_owned();
    if config.chat_model_for(&profile.id) != Some(model.as_str())
        && !crate::provider_runtime::accepts_unlisted_models(&profile)
        && !catalog.iter().any(|info| info.id == model)
    {
        return Err(unknown_reference("model", &[model]));
    }
    Ok(ExperimentModel {
        profile_id: profile.id,
        model,
    })
}
