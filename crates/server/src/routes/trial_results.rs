use std::collections::BTreeMap;

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde::Deserialize;

use rushdino_agent::{
    experiments::{
        judge::pick_judge, results::ExperimentResults, unknown_reference, Judgement, VerdictRequest,
    },
    VerdictSaved,
};
use rushdino_common::{AppConfig, AppError, Result};

use super::trials::{model_provider, project_path};
use crate::state::AppState;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JudgeRequest {
    /// Defaults to a configured model none of the compared Variants use.
    pub profile_id: Option<String>,
    /// Defaults to the chat model.
    pub model: Option<String>,
}

pub async fn get_results(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<ExperimentResults>> {
    let engine = state.engine()?;
    let mut folders = BTreeMap::new();
    for input in engine.trials().inputs(&id).await? {
        let Some(project) = input.project_id else {
            continue;
        };
        if folders.contains_key(&project) {
            continue;
        }
        match project_path(&state, &project).await {
            Ok(path) => {
                folders.insert(project, path);
            }
            Err(AppError::NotFound(_) | AppError::Validation(_)) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(Json(engine.experiment_results(&id, &folders).await?))
}

pub async fn put_verdict(
    Path((id, input_id)): Path<(String, String)>,
    State(state): State<AppState>,
    Json(payload): Json<VerdictRequest>,
) -> Result<Json<VerdictSaved>> {
    let engine = state.engine()?;
    let input = engine.trials().input(&id, &input_id).await?;
    let folder = match &input.project_id {
        Some(project) => project_path(&state, project).await.ok(),
        None => None,
    };
    Ok(Json(
        engine.save_verdict(&id, &input_id, payload, folder).await?,
    ))
}

/// Runs an advisory blind comparison of the input's completed outputs.
pub async fn judge_input(
    Path((id, input_id)): Path<(String, String)>,
    State(state): State<AppState>,
    Json(payload): Json<JudgeRequest>,
) -> Result<(StatusCode, Json<Judgement>)> {
    let engine = state.engine()?;
    let config = AppConfig::load_from_path(&state.config_path)?;
    let requested = match payload.profile_id.as_deref().map(str::trim) {
        Some(profile_id) if !profile_id.is_empty() => {
            let profile = config
                .profiles
                .iter()
                .find(|p| p.id == profile_id)
                .ok_or_else(|| unknown_reference("profile", &[profile_id.to_owned()]))?;
            let model = payload
                .model
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .or_else(|| config.chat_model_for(&profile.id))
                .ok_or_else(|| AppError::Validation("Choose a model to judge with".to_owned()))?;
            Some((profile.id.clone(), model.to_owned()))
        }
        _ => None,
    };
    let mut candidates: Vec<(String, String)> = Vec::new();
    let effective = state.runtime_status().effective_profile_id;
    let default = effective.as_deref();
    for profile in config
        .profiles
        .iter()
        .filter(|p| Some(p.id.as_str()) == default)
        .chain(
            config
                .profiles
                .iter()
                .filter(|p| Some(p.id.as_str()) != default),
        )
    {
        if let Some(model) = config.chat_model_for(&profile.id) {
            candidates.push((profile.id.clone(), model.to_owned()));
        }
    }
    let variants = engine.experiments().variants(&id).await?;
    let trials = engine.trials().trials(&input_id).await?;
    let models: Vec<String> = variants
        .into_iter()
        .filter(|v| trials.iter().any(|t| t.variant_id == v.id))
        .map(|v| v.spec.model.model)
        .collect();
    let judge = pick_judge(requested, &candidates, &models)
        .ok_or_else(|| AppError::Validation("no model is configured to judge".to_owned()))?;
    let provider = model_provider(&state, &config, &judge.profile_id, &judge.model).await?;
    let judgement = engine.judge_input(&id, &input_id, judge, provider).await?;
    Ok((StatusCode::CREATED, Json(judgement)))
}
