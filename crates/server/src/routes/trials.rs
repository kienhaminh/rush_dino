use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};

use rushdino_agent::{
    experiments::{workspace_limits, ExperimentView, Trial, TrialInput, VariantView},
    workspace_fork::{self, ApplyReport, Diff},
    AgentEngine, TrialRun,
};
use rushdino_common::{AppConfig, AppError, CredentialsConfig, RefusalKind, Result};
use rushdino_providers::{types::ProviderConfig, Provider};

use crate::{provider_runtime::resolve_profile_provider, state::AppState};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunTrialsRequest {
    pub input: String,
    /// Defaults to every active Variant of the Experiment.
    pub variant_ids: Option<Vec<String>>,
    pub repeats: Option<u32>,
    /// The Project whose folder each Trial gets a copy of; none gives an empty folder.
    pub project_id: Option<String>,
    /// Results for blocked tools, by tool name.
    #[serde(default)]
    pub fixtures: BTreeMap<String, String>,
}

#[derive(Debug, Serialize)]
pub struct TrialsResponse {
    pub input: TrialInput,
    pub trials: Vec<Trial>,
}

/// Queues the Trials and runs them in the background.
pub async fn run_trials(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<RunTrialsRequest>,
) -> Result<(StatusCode, Json<TrialsResponse>)> {
    let engine = state.engine()?;
    let input = payload.input.trim();
    if input.is_empty() {
        return Err(AppError::Validation("trial input is required".to_owned()));
    }
    let experiment = active_experiment(&engine, &id).await?;
    let variants = select_variants(experiment, payload.variant_ids.as_deref())?;
    let config = AppConfig::load_from_path(&state.config_path)?;
    let repeats = repeats_of(payload.repeats, &config)?;
    let workspace = workspace_for(&state, &config, payload.project_id.as_deref()).await?;
    let providers = variant_providers(&state, &config, &variants).await?;

    let input = engine
        .trials()
        .create_input(&id, input, payload.project_id.as_deref(), &payload.fixtures)
        .await?;
    let trials = engine.queue_trials(&input, &variants, repeats).await?;
    let runs = trial_runs(&trials, &variants, &providers);
    engine.spawn_trials(input.clone(), workspace, runs, config.experiments.clone());
    Ok((StatusCode::ACCEPTED, Json(TrialsResponse { input, trials })))
}

pub(super) async fn active_experiment(engine: &AgentEngine, id: &str) -> Result<ExperimentView> {
    let experiment = engine.experiment_view(id).await?;
    if experiment.experiment.archived_at.is_some() {
        return Err(AppError::Refused {
            kind: RefusalKind::Conflict,
            code: rushdino_agent::experiments::CODE_EXPERIMENT_ARCHIVED,
            message: format!("experiment {id} is archived"),
        });
    }
    Ok(experiment)
}

/// The requested active Variants, or all of them.
pub(super) fn select_variants(
    experiment: ExperimentView,
    ids: Option<&[String]>,
) -> Result<Vec<VariantView>> {
    let id = &experiment.experiment.id;
    let variants: Vec<VariantView> = match ids {
        Some(ids) => ids
            .iter()
            .map(|wanted| {
                experiment
                    .variants
                    .iter()
                    .find(|v| &v.id == wanted && v.archived_at.is_none())
                    .cloned()
                    .ok_or_else(|| {
                        AppError::NotFound(format!("variant {wanted} in experiment {id}"))
                    })
            })
            .collect::<Result<_>>()?,
        None => experiment
            .variants
            .into_iter()
            .filter(|v| v.archived_at.is_none())
            .collect(),
    };
    if variants.is_empty() {
        return Err(AppError::Validation(
            "the experiment has no active variants".to_owned(),
        ));
    }
    Ok(variants)
}

pub(super) fn repeats_of(requested: Option<u32>, config: &AppConfig) -> Result<u32> {
    let repeats = requested.unwrap_or(config.experiments.repeats);
    if repeats == 0 {
        return Err(AppError::Validation(
            "repeats must be at least 1".to_owned(),
        ));
    }
    Ok(repeats)
}

/// The Project folder a Trial copies, checked against the copy limits.
pub(super) async fn workspace_for(
    state: &AppState,
    config: &AppConfig,
    project_id: Option<&str>,
) -> Result<Option<PathBuf>> {
    let Some(project) = project_id else {
        return Ok(None);
    };
    let path = project_path(state, project).await?;
    let (measured, limits) = (path.clone(), workspace_limits(&config.experiments));
    workspace_fork::blocking(move || workspace_fork::measure(&measured, limits)).await?;
    Ok(Some(path))
}

pub(super) async fn variant_providers(
    state: &AppState,
    config: &AppConfig,
    variants: &[VariantView],
) -> Result<Vec<Arc<Provider>>> {
    let mut providers = Vec::new();
    for variant in variants {
        providers.push(
            model_provider(
                state,
                config,
                &variant.spec.model.profile_id,
                &variant.spec.model.model,
            )
            .await?,
        );
    }
    Ok(providers)
}

/// `providers` are by index into `variants`.
pub(super) fn trial_runs(
    trials: &[Trial],
    variants: &[VariantView],
    providers: &[Arc<Provider>],
) -> Vec<TrialRun> {
    trials
        .iter()
        .map(|trial| {
            let index = variants
                .iter()
                .position(|v| v.id == trial.variant_id)
                .expect("trial of a queued variant");
            TrialRun {
                trial: trial.clone(),
                variant: variants[index].clone(),
                provider: providers[index].clone(),
            }
        })
        .collect()
}

pub async fn get_input_trials(
    Path((id, input_id)): Path<(String, String)>,
    State(state): State<AppState>,
) -> Result<Json<TrialsResponse>> {
    let engine = state.engine()?;
    let input = engine.trials().input(&id, &input_id).await?;
    let trials = engine.trials().trials(&input_id).await?;
    Ok(Json(TrialsResponse { input, trials }))
}

pub async fn get_trial_diff(
    Path((id, trial_id)): Path<(String, String)>,
    State(state): State<AppState>,
) -> Result<Json<Diff>> {
    Ok(Json(state.engine()?.trial_diff(&id, &trial_id).await?))
}

/// Applies the Trial's diff to its input's Project folder.
pub async fn apply_trial(
    Path((id, trial_id)): Path<(String, String)>,
    State(state): State<AppState>,
) -> Result<Json<ApplyReport>> {
    let engine = state.engine()?;
    let trial = engine.trials().trial(&trial_id).await?;
    if trial.experiment_id != id {
        return Err(AppError::NotFound(format!(
            "trial {trial_id} in experiment {id}"
        )));
    }
    let input = engine.trials().input(&id, &trial.input_id).await?;
    let project = input.project_id.ok_or_else(|| {
        AppError::Validation(format!("trial {trial_id} ran without a project folder"))
    })?;
    let target = project_path(&state, &project).await?;
    Ok(Json(engine.apply_trial(&trial, target).await?))
}

pub(super) async fn project_path(state: &AppState, project_id: &str) -> Result<PathBuf> {
    let path: Option<String> = sqlx::query_scalar("SELECT path FROM projects WHERE id = ?")
        .bind(project_id)
        .fetch_optional(state.pool().as_ref())
        .await?;
    let path = path.ok_or_else(|| AppError::NotFound(format!("project {project_id}")))?;
    if path.trim().is_empty() {
        return Err(AppError::Validation(format!(
            "project {project_id} has no folder"
        )));
    }
    Ok(PathBuf::from(path))
}

/// A provider for `profile_id` running `model`.
pub(super) async fn model_provider(
    state: &AppState,
    config: &AppConfig,
    profile_id: &str,
    model: &str,
) -> Result<Arc<Provider>> {
    let mut credentials = CredentialsConfig::load_from_path(&state.credentials_path)?;
    let resolved = resolve_profile_provider(
        config,
        &mut credentials,
        &state.credentials_path,
        profile_id,
    )
    .await?;
    let mut provider_config = resolved.provider_config;
    match &mut provider_config {
        ProviderConfig::Ollama { model: slot, .. }
        | ProviderConfig::OpenAI { model: slot, .. }
        | ProviderConfig::OpenRouter { model: slot, .. }
        | ProviderConfig::Anthropic { model: slot, .. }
        | ProviderConfig::OpenCode { model: slot, .. }
        | ProviderConfig::Vercel { model: slot, .. } => {
            *slot = model.to_owned();
        }
    }
    Ok(Arc::new(Provider::from_config(&provider_config)?))
}
