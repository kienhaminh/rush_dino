//! Benchmark suites, their runs against an Experiment's Variants, and the
//! operator's drift schedules.
use std::sync::Arc;

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};

use rushdino_agent::{
    experiments::{
        results::SuiteRunResults, ScheduleUpdate, Suite, SuiteInput, SuiteRun, SuiteSchedule,
        SuiteVersion, VariantRequest, VariantView, WebFixture, CODE_SUITE_ARCHIVED,
    },
    AgentEngine, SuiteInputRun,
};
use rushdino_common::{AppConfig, AppError, RefusalKind, Result};

use super::trials::{
    active_experiment, project_path, repeats_of, select_variants, trial_runs, variant_providers,
    workspace_for, TrialsResponse,
};
use crate::state::AppState;

/// Name of the Variant a scheduled run resolves from the live configuration.
pub const CURRENT_CONFIGURATION: &str = "Current configuration";

const DEFAULT_INTERVAL_HOURS: i64 = 24;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateSuiteRequest {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub inputs: Vec<SuiteInput>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AddVersionRequest {
    pub inputs: Vec<SuiteInput>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunSuiteRequest {
    pub suite_id: String,
    /// Defaults to the latest version.
    pub version: Option<i64>,
    /// Defaults to every active Variant of the Experiment.
    pub variant_ids: Option<Vec<String>>,
    pub repeats: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateScheduleRequest {
    pub interval_hours: Option<i64>,
    /// Pins a version; none runs the latest at each firing.
    pub version: Option<i64>,
    pub repeats: Option<u32>,
}

#[derive(Debug, Serialize)]
pub struct Items<T> {
    pub items: Vec<T>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SuiteView {
    #[serde(flatten)]
    pub suite: Suite,
    pub versions: Vec<SuiteVersion>,
    pub schedules: Vec<SuiteSchedule>,
    pub runs: Vec<SuiteRun>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SuiteRunQueued {
    pub run: SuiteRun,
    pub inputs: Vec<TrialsResponse>,
}

async fn valid_inputs(state: &AppState, mut inputs: Vec<SuiteInput>) -> Result<Vec<SuiteInput>> {
    if inputs.is_empty() {
        return Err(AppError::Validation(
            "a suite needs at least one input".to_owned(),
        ));
    }
    for input in &mut inputs {
        input.input = input.input.trim().to_owned();
        if input.input.is_empty() {
            return Err(AppError::Validation(
                "suite inputs must not be empty".to_owned(),
            ));
        }
        input.project_id = input
            .project_id
            .take()
            .map(|id| id.trim().to_owned())
            .filter(|id| !id.is_empty());
        if let Some(project) = &input.project_id {
            project_path(state, project).await?;
        }
    }
    Ok(inputs)
}

async fn suite_view(engine: &AgentEngine, id: &str) -> Result<SuiteView> {
    let suites = engine.suites();
    Ok(SuiteView {
        suite: suites.suite(id).await?,
        versions: suites.versions(id).await?,
        schedules: suites.schedules(id).await?,
        runs: suites.runs(id).await?,
    })
}

fn archived(suite: &Suite) -> Result<()> {
    match suite.archived_at {
        Some(_) => Err(AppError::Refused {
            kind: RefusalKind::Conflict,
            code: CODE_SUITE_ARCHIVED,
            message: format!("suite {} is archived", suite.id),
        }),
        None => Ok(()),
    }
}

pub async fn list_suites(State(state): State<AppState>) -> Result<Json<Items<Suite>>> {
    let items = state.engine()?.suites().list_suites().await?;
    Ok(Json(Items { items }))
}

pub async fn create_suite(
    State(state): State<AppState>,
    Json(payload): Json<CreateSuiteRequest>,
) -> Result<(StatusCode, Json<SuiteView>)> {
    let name = payload.name.trim();
    if name.is_empty() {
        return Err(AppError::Validation("suite name is required".to_owned()));
    }
    let inputs = valid_inputs(&state, payload.inputs).await?;
    let engine = state.engine()?;
    let suite = engine
        .suites()
        .create_suite(name, payload.description.trim(), &inputs)
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(suite_view(&engine, &suite.id).await?),
    ))
}

pub async fn get_suite(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<SuiteView>> {
    let engine = state.engine()?;
    Ok(Json(suite_view(&engine, &id).await?))
}

pub async fn add_version(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<AddVersionRequest>,
) -> Result<(StatusCode, Json<SuiteVersion>)> {
    let engine = state.engine()?;
    archived(&engine.suites().suite(&id).await?)?;
    let inputs = valid_inputs(&state, payload.inputs).await?;
    let version = engine.suites().add_version(&id, &inputs).await?;
    Ok((StatusCode::CREATED, Json(version)))
}

pub async fn archive_suite(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<Suite>> {
    Ok(Json(state.engine()?.suites().archive_suite(&id).await?))
}

pub async fn get_web_fixtures(
    Path((id, version)): Path<(String, i64)>,
    State(state): State<AppState>,
) -> Result<Json<Items<WebFixture>>> {
    let engine = state.engine()?;
    engine.suites().version(&id, Some(version)).await?;
    let items = engine.suites().web_fixtures(&id, version).await?;
    Ok(Json(Items { items }))
}

/// Runs every input of a suite version against the Experiment's Variants.
pub async fn run_suite(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<RunSuiteRequest>,
) -> Result<(StatusCode, Json<SuiteRunQueued>)> {
    let engine = state.engine()?;
    let experiment = active_experiment(&engine, &id).await?;
    let variants = select_variants(experiment, payload.variant_ids.as_deref())?;
    let queued = start_run(
        &state,
        &engine,
        RunWorkflow {
            experiment_id: &id,
            suite_id: &payload.suite_id,
            version: payload.version,
            variants,
            repeats: payload.repeats,
            schedule_id: None,
        },
    )
    .await?;
    Ok((StatusCode::ACCEPTED, Json(queued)))
}

pub async fn get_suite_run(
    Path(run_id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<SuiteRunResults>> {
    Ok(Json(state.engine()?.suite_run_results(&run_id).await?))
}

/// Creates a disabled schedule and the Experiment its runs go to.
pub async fn create_schedule(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<CreateScheduleRequest>,
) -> Result<(StatusCode, Json<SuiteSchedule>)> {
    let engine = state.engine()?;
    let suite = engine.suites().suite(&id).await?;
    archived(&suite)?;
    if let Some(version) = payload.version {
        engine.suites().version(&id, Some(version)).await?;
    }
    let interval = valid_interval(payload.interval_hours.unwrap_or(DEFAULT_INTERVAL_HOURS))?;
    if payload.repeats == Some(0) {
        return Err(AppError::Validation(
            "repeats must be at least 1".to_owned(),
        ));
    }
    let experiment = engine
        .experiments()
        .create_experiment(
            &format!("Drift: {}", suite.name),
            &format!(
                "Scheduled runs of suite {} against the current configuration",
                suite.id
            ),
        )
        .await?;
    let schedule = engine
        .suites()
        .create_schedule(
            &id,
            &experiment.id,
            payload.version,
            interval,
            payload.repeats,
        )
        .await?;
    Ok((StatusCode::CREATED, Json(schedule)))
}

pub async fn update_schedule(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(payload): Json<ScheduleUpdate>,
) -> Result<Json<SuiteSchedule>> {
    let engine = state.engine()?;
    let schedule = engine.suites().schedule(&id).await?;
    if payload.enabled == Some(true) {
        archived(&engine.suites().suite(&schedule.suite_id).await?)?;
    }
    if let Some(interval) = payload.interval_hours {
        valid_interval(interval)?;
    }
    if payload.repeats == Some(0) {
        return Err(AppError::Validation(
            "repeats must be at least 1".to_owned(),
        ));
    }
    Ok(Json(
        engine
            .suites()
            .update_schedule(&id, &payload, Utc::now())
            .await?,
    ))
}

fn valid_interval(hours: i64) -> Result<i64> {
    if hours < 1 {
        return Err(AppError::Validation(
            "intervalHours must be at least 1".to_owned(),
        ));
    }
    Ok(hours)
}

/// Runs the schedule's suite against a Variant of the current configuration.
pub(crate) async fn start_scheduled(
    state: &AppState,
    engine: &Arc<AgentEngine>,
    schedule: &SuiteSchedule,
) -> Result<SuiteRun> {
    let request = VariantRequest::default();
    let model = super::experiments::resolve_model(state, &request)?;
    let saved = engine
        .save_variant(
            &schedule.experiment_id,
            Some(CURRENT_CONFIGURATION.to_owned()),
            model,
            request,
            None,
        )
        .await?;
    let queued = start_run(
        state,
        engine,
        RunWorkflow {
            experiment_id: &schedule.experiment_id,
            suite_id: &schedule.suite_id,
            version: schedule.version,
            variants: vec![saved.variant],
            repeats: schedule.repeats,
            schedule_id: Some(&schedule.id),
        },
    )
    .await?;
    Ok(queued.run)
}

struct RunWorkflow<'a> {
    experiment_id: &'a str,
    suite_id: &'a str,
    version: Option<i64>,
    variants: Vec<VariantView>,
    repeats: Option<u32>,
    schedule_id: Option<&'a str>,
}

async fn start_run(
    state: &AppState,
    engine: &Arc<AgentEngine>,
    request: RunWorkflow<'_>,
) -> Result<SuiteRunQueued> {
    let suites = engine.suites();
    archived(&suites.suite(request.suite_id).await?)?;
    let version = suites.version(request.suite_id, request.version).await?;
    let config = AppConfig::load_from_path(&state.config_path)?;
    let repeats = repeats_of(request.repeats, &config)?;
    let mut workspaces = Vec::with_capacity(version.inputs.len());
    for input in &version.inputs {
        workspaces.push(workspace_for(state, &config, input.project_id.as_deref()).await?);
    }
    let providers = variant_providers(state, &config, &request.variants).await?;

    let run = suites
        .create_run(&version, request.experiment_id, request.schedule_id)
        .await?;
    let mut queued = Vec::with_capacity(version.inputs.len());
    let mut inputs = Vec::with_capacity(version.inputs.len());
    for ((position, suite_input), workspace) in version.inputs.iter().enumerate().zip(workspaces) {
        let position = position as i64;
        let input = engine
            .trials()
            .create_input(
                request.experiment_id,
                &suite_input.input,
                suite_input.project_id.as_deref(),
                &suite_input.fixtures,
                &suite_input.cli,
            )
            .await?;
        suites.add_run_input(&run.id, position, &input.id).await?;
        suites.seed_web_cache(&run, position, &input.id).await?;
        let trials = engine
            .queue_trials(&input, &request.variants, repeats)
            .await?;
        inputs.push(SuiteInputRun {
            position,
            input: input.clone(),
            workspace,
            runs: trial_runs(&trials, &request.variants, &providers),
        });
        queued.push(TrialsResponse { input, trials });
    }
    let run = suites.run(&run.id).await?;
    engine.spawn_suite_run(run.clone(), inputs, config.experiments.clone());
    Ok(SuiteRunQueued {
        run,
        inputs: queued,
    })
}
