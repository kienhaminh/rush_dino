//! Routes for the Research Space (`builtin:research`): projects, experiment branches, and
//! Main-led experiment turns (docs/features/research.md).
//! Shared domain queries, git helpers, and run/paper recording live in `crate::spaces::research`.

use axum::{
    extract::{Path as AxumPath, Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use rushdino_agent::conversation::ConversationManager;
use rushdino_common::{
    commands::CommandStatus, error::RefusalKind, models::LOCAL_CONVERSATION_OWNER_ID, AppError,
    Result,
};

use crate::spaces::build::project_source;
use crate::spaces::research::{
    checked_status, create_experiment_branch, create_experiment_row, create_paper_row,
    create_project_row, create_run_row, current_branch, delete_experiment_row, delete_paper_row,
    delete_project_row, ensure_project_free, get_experiment_detail, get_project_detail,
    list_experiment_rows_from, load_experiment_in, load_project, load_projects,
    mark_experiment_running_if_planned, short_label, touch_experiment, update_experiment_row,
    update_project_row, update_run_row, CreatePaperRequest, ResearchExperiment, ResearchPaper,
    ResearchProject, ResearchRun, RunInput, UpdateExperimentRequest, EXPERIMENT_STATUSES,
};
use crate::state::AppState;

const RESEARCH_SPACE_ID: &str = "research";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateProjectRequest {
    pub path: String,
    pub name: Option<String>,
    pub primary_metric: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProjectRequest {
    pub name: Option<String>,
    pub primary_metric: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListExperimentsQuery {
    pub project_id: Option<String>,
    pub status: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateExperimentRequest {
    pub project_id: String,
    pub title: String,
    pub parent_id: Option<String>,
    pub hypothesis: Option<String>,
    pub command: Option<String>,
    pub initial_message: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SteeringInput {
    pub run_id: String,
    pub request_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendExperimentMessageRequest {
    pub message: String,
    pub steering: Option<SteeringInput>,
}

fn require_research_enabled(state: &AppState) -> Result<()> {
    let enabled = state
        .runtime
        .spaces()
        .is_some_and(|spaces| spaces.is_enabled(RESEARCH_SPACE_ID));
    if !enabled {
        return Err(AppError::Refused {
            kind: RefusalKind::Conflict,
            code: "space_disabled",
            message: "space `research` is off".into(),
        });
    }
    Ok(())
}

fn validate_folder(state: &AppState, raw: &str) -> Result<std::path::PathBuf> {
    project_source::validate_folder(raw, &state.config().data_dir, dirs::home_dir().as_deref())
}

async fn list_experiment_rows(
    state: &AppState,
    project_id: Option<&str>,
    status: Option<&str>,
) -> Result<Vec<ResearchExperiment>> {
    list_experiment_rows_from(
        state.pool().as_ref(),
        state.runtime.agent_runtime().as_ref(),
        project_id,
        status,
    )
    .await
}

async fn load_experiment(state: &AppState, id: &str) -> Result<ResearchExperiment> {
    load_experiment_in(
        state.pool().as_ref(),
        state.runtime.agent_runtime().as_ref(),
        id,
    )
    .await
}

// ---- Projects -------------------------------------------------------------------------------

pub async fn list_projects(State(state): State<AppState>) -> Result<Json<Value>> {
    require_research_enabled(&state)?;
    let items = load_projects(state.pool().as_ref(), None).await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_project(
    State(state): State<AppState>,
    Json(payload): Json<CreateProjectRequest>,
) -> Result<Json<ResearchProject>> {
    require_research_enabled(&state)?;
    let folder = validate_folder(&state, payload.path.trim())?;
    let name = match payload
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(name) => short_label(name, "project name", 120)?,
        None => folder
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("project")
            .to_owned(),
    };
    let primary_metric = match payload.primary_metric.as_deref() {
        Some(metric) => short_label(metric, "primary metric", 40)?,
        None => "success".to_owned(),
    };
    let branch = current_branch(&folder);
    Ok(Json(
        create_project_row(
            state.pool().as_ref(),
            &name,
            folder.to_string_lossy().as_ref(),
            &branch,
            &primary_metric,
        )
        .await?,
    ))
}

pub async fn get_project(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_research_enabled(&state)?;
    Ok(Json(
        get_project_detail(
            state.pool().as_ref(),
            state.runtime.agent_runtime().as_ref(),
            &id,
        )
        .await?,
    ))
}

pub async fn update_project(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<UpdateProjectRequest>,
) -> Result<Json<ResearchProject>> {
    require_research_enabled(&state)?;
    let current = load_project(state.pool().as_ref(), &id).await?;
    let name = match payload.name.as_deref() {
        Some(name) => short_label(name, "project name", 120)?,
        None => current.name,
    };
    let metric = match payload.primary_metric.as_deref() {
        Some(metric) => short_label(metric, "primary metric", 40)?,
        None => current.primary_metric,
    };
    Ok(Json(
        update_project_row(state.pool().as_ref(), &id, &name, &metric).await?,
    ))
}

pub async fn delete_project(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_research_enabled(&state)?;
    delete_project_row(state.pool().as_ref(), &id).await?;
    Ok(Json(json!({ "deleted": true, "id": id })))
}

// ---- Experiments ----------------------------------------------------------------------------

pub async fn list_experiments(
    State(state): State<AppState>,
    Query(query): Query<ListExperimentsQuery>,
) -> Result<Json<Value>> {
    require_research_enabled(&state)?;
    let status = query
        .status
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| checked_status(s, EXPERIMENT_STATUSES, "experiment"))
        .transpose()?;
    let project = query.project_id.as_deref().filter(|s| !s.trim().is_empty());
    let items = list_experiment_rows(&state, project, status.as_deref()).await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_experiment(
    State(state): State<AppState>,
    Json(payload): Json<CreateExperimentRequest>,
) -> Result<Json<ResearchExperiment>> {
    require_research_enabled(&state)?;
    let title = short_label(&payload.title, "experiment title", 160)?;
    let project = load_project(state.pool().as_ref(), payload.project_id.trim()).await?;
    let folder = validate_folder(&state, &project.path)?;
    let parent = match payload
        .parent_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(parent_id) => {
            let parent = load_experiment(&state, parent_id).await?;
            if parent.project_id != project.id {
                return Err(AppError::Validation(
                    "the parent experiment belongs to another project".into(),
                ));
            }
            Some(parent)
        }
        None => None,
    };
    let initial_message = payload
        .initial_message
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_owned);
    if initial_message.is_some() {
        // Checked before anything is made, so a refused first turn leaves no experiment behind.
        ensure_project_free(
            state.pool().as_ref(),
            state.runtime.agent_runtime().as_ref(),
            state.engine().ok().as_deref(),
            &project.id,
            None,
        )
        .await?;
        state.engine()?;
    }

    let id = Uuid::new_v4().to_string();
    let parent_branch = parent.as_ref().and_then(|p| p.branch_name.clone());
    let base_branch = parent_branch
        .clone()
        .unwrap_or_else(|| current_branch(&folder));
    let branch_name = create_experiment_branch(&folder, &title, &id, parent_branch.as_deref());
    let conversation = ConversationManager::new(state.pool())
        .create_owned_conversation(
            LOCAL_CONVERSATION_OWNER_ID,
            "session",
            &format!("Research: {title}"),
        )
        .await?;
    create_experiment_row(
        state.pool().as_ref(),
        &id,
        &project.id,
        parent.as_ref().map(|p| p.id.as_str()),
        &title,
        payload.hypothesis.as_deref().map(str::trim).unwrap_or(""),
        payload.command.as_deref().map(str::trim).unwrap_or(""),
        &base_branch,
        branch_name.as_deref(),
        &conversation.id,
    )
    .await?;

    if let Some(message) = initial_message {
        send_to_main(&state, &id, &message).await?;
    }
    Ok(Json(load_experiment(&state, &id).await?))
}

pub async fn get_experiment(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_research_enabled(&state)?;
    Ok(Json(
        get_experiment_detail(&state.pool(), state.runtime.agent_runtime().as_ref(), &id).await?,
    ))
}

pub async fn update_experiment(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<UpdateExperimentRequest>,
) -> Result<Json<ResearchExperiment>> {
    require_research_enabled(&state)?;
    Ok(Json(
        update_experiment_row(
            state.pool().as_ref(),
            state.runtime.agent_runtime().as_ref(),
            &id,
            payload,
        )
        .await?,
    ))
}

pub async fn delete_experiment(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_research_enabled(&state)?;
    delete_experiment_row(state.pool().as_ref(), &id).await?;
    Ok(Json(json!({ "deleted": true, "id": id })))
}

fn experiment_prompt(
    experiment: &ResearchExperiment,
    project: &ResearchProject,
    message: &str,
) -> String {
    let branch = experiment
        .branch_name
        .as_deref()
        .unwrap_or("(none: work on the current branch)");
    let or_none = |value: &str| {
        if value.trim().is_empty() {
            "(not set)".to_owned()
        } else {
            value.trim().to_owned()
        }
    };
    format!(
        "[Research Experiment: {id} | Project: {project_name} ({project_id}) | Folder: {folder} | Branch: {branch} | From: {base} | Primary metric: {metric} | Mission: {mission}]\n\
         Hypothesis: {hypothesis}\nCommand: {command}\n\n{message}",
        id = experiment.id,
        project_name = project.name,
        project_id = project.id,
        folder = project.path,
        base = experiment.base_branch,
        metric = project.primary_metric,
        mission = experiment.mission_id,
        hypothesis = or_none(&experiment.hypothesis),
        command = or_none(&experiment.command),
    )
}

/// Starts Main on the experiment's conversation and mission, fenced to the project folder. Refuses
/// while another experiment in the same project has an active run.
async fn send_to_main(state: &AppState, id: &str, message: &str) -> Result<Value> {
    let experiment = load_experiment(state, id).await?;
    let project = load_project(state.pool().as_ref(), &experiment.project_id).await?;
    ensure_project_free(
        state.pool().as_ref(),
        state.runtime.agent_runtime().as_ref(),
        state.engine().ok().as_deref(),
        &project.id,
        Some(&experiment.id),
    )
    .await?;
    // Re-checked on every turn so a folder removed or moved since never runs unfenced.
    let folder = validate_folder(state, &project.path)?;
    rushdino_agent::mission_folders::pin(state.pool().as_ref(), &experiment.mission_id, &folder)
        .await?;
    let owner = state.operator.principal().id;
    let logical_owner =
        rushdino_common::digest::sha256_hex(json!([owner, Value::Null]).to_string());
    let request_id = Uuid::new_v4().to_string();
    let admission = crate::run_operations::start_with_mission(
        state.runtime.as_ref(),
        &logical_owner,
        None,
        &request_id,
        crate::run_operations::StartRunInput {
            message: experiment_prompt(&experiment, &project, message),
            conversation_id: Some(experiment.conversation_id.clone()),
            session_id: None,
            profile_id: None,
            model: None,
            thinking_mode: None,
            skill_names: vec!["research-workflow".to_owned()],
        },
        Some(experiment.mission_id.clone()),
    )
    .await?;
    let data = match (admission.status, admission.data) {
        (CommandStatus::Accepted | CommandStatus::Succeeded, Some(data)) => data,
        _ => {
            return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "run_admission_unknown",
                message: format!("Run admission outcome is unknown for request {request_id}."),
            });
        }
    };
    mark_experiment_running_if_planned(state.pool().as_ref(), id, &experiment.status).await?;
    let run = state.runtime.agent_runtime().get_run(&data.run.id).await?;
    Ok(serde_json::to_value(run).unwrap_or(json!({ "id": data.run.id })))
}

pub async fn send_experiment_message(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<SendExperimentMessageRequest>,
) -> Result<Json<Value>> {
    require_research_enabled(&state)?;
    let message = payload.message.trim();
    if message.is_empty() {
        return Err(AppError::Validation("message is required".into()));
    }
    let run = if let Some(steering) = payload.steering {
        load_experiment(&state, &id).await?;
        let snapshot = state
            .engine()?
            .steer_run(&steering.run_id, &steering.request_id, message)
            .await?;
        serde_json::to_value(snapshot).unwrap_or(Value::Null)
    } else {
        send_to_main(&state, &id, message).await?
    };
    touch_experiment(state.pool().as_ref(), &id).await?;
    Ok(Json(json!({
        "experiment": load_experiment(&state, &id).await?,
        "run": run,
    })))
}

// ---- Runs -----------------------------------------------------------------------------------

pub async fn create_run(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<RunInput>,
) -> Result<Json<ResearchRun>> {
    require_research_enabled(&state)?;
    Ok(Json(
        create_run_row(
            state.pool().as_ref(),
            state.runtime.agent_runtime().as_ref(),
            &id,
            payload,
        )
        .await?,
    ))
}

pub async fn update_run(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<RunInput>,
) -> Result<Json<ResearchRun>> {
    require_research_enabled(&state)?;
    Ok(Json(
        update_run_row(state.pool().as_ref(), &id, payload).await?,
    ))
}

// ---- Papers ---------------------------------------------------------------------------------

pub async fn create_paper(
    AxumPath(project_id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<CreatePaperRequest>,
) -> Result<Json<ResearchPaper>> {
    require_research_enabled(&state)?;
    Ok(Json(
        create_paper_row(
            state.pool().as_ref(),
            state.runtime.agent_runtime().as_ref(),
            &project_id,
            payload,
        )
        .await?,
    ))
}

pub async fn delete_paper(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_research_enabled(&state)?;
    delete_paper_row(state.pool().as_ref(), &id).await?;
    Ok(Json(json!({ "deleted": true, "id": id })))
}
