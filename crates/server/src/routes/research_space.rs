//! Routes for the Research Space (`builtin:research`): projects, experiment branches, and
//! Main-led experiment turns (docs/features/research.md).
//! Shared domain queries and run/paper recording live in `crate::research_space_domain`.

use std::path::Path;
use std::process::Command;

use axum::{
    extract::{Path as AxumPath, Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use rushdino_agent::{conversation::ConversationManager, RunListFilter};
use rushdino_common::{
    commands::CommandStatus, error::RefusalKind, models::LOCAL_CONVERSATION_OWNER_ID, AppError,
    Result,
};

use crate::research_space_domain::{
    checked_status, create_paper_row, create_run_row, get_experiment_detail, get_project_detail,
    is_active_run, list_experiment_rows_from, load_experiment_in, load_project, load_projects,
    now_iso, short_label, touch_project, update_experiment_row, update_run_row, CreatePaperRequest,
    ResearchExperiment, ResearchPaper, ResearchProject, ResearchRun, RunInput,
    UpdateExperimentRequest, EXPERIMENT_STATUSES,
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

fn slugify(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 32 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_owned();
    if trimmed.is_empty() {
        "experiment".to_owned()
    } else {
        trimmed
    }
}

/// `git -C <folder>` with the repository's hooks and fsmonitor turned off: the folder is writable
/// to its experiments' turns, and the server runs these commands outside the fence.
fn git(folder: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
        ])
        .arg("-C")
        .arg(folder);
    command
}

fn git_stdout(folder: &Path, args: &[&str]) -> Option<String> {
    let output = git(folder).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

fn is_repo_top_level(folder: &Path) -> bool {
    let top = git_stdout(folder, &["rev-parse", "--show-toplevel"])
        .and_then(|top| Path::new(&top).canonicalize().ok());
    top.is_some() && top == folder.canonicalize().ok()
}

/// The branch the folder has checked out, for display only: it is never passed back to git, since
/// the folder is writable to the experiment's turns and a branch name there could read as an option.
fn current_branch(folder: &Path) -> String {
    git_stdout(folder, &["rev-parse", "--abbrev-ref", "HEAD"])
        .filter(|branch| branch != "HEAD")
        .unwrap_or_else(|| "main".to_owned())
}

/// A branch name the server created, safe to name a ref: `orx/` plus a slug.
fn is_experiment_branch(name: &str) -> bool {
    name.strip_prefix("orx/").is_some_and(|slug| {
        !slug.is_empty()
            && !slug.starts_with('-')
            && slug
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    })
}

/// Creates `orx/<slug>` with `git branch` (never a checkout, so no file in the folder changes),
/// from the parent's branch or else from `HEAD`. The start point is `HEAD` or a
/// `refs/heads/orx/...` ref the server made, never a name read from the repository, and
/// `--end-of-options` keeps it from reading as an option. Returns `None` when the folder is not a
/// repository's top level or git refuses.
fn create_experiment_branch(
    folder: &Path,
    title: &str,
    id: &str,
    parent_branch: Option<&str>,
) -> Option<String> {
    if !is_repo_top_level(folder) {
        return None;
    }
    let start = match parent_branch {
        Some(branch) if is_experiment_branch(branch) => format!("refs/heads/{branch}"),
        Some(_) => return None,
        None => "HEAD".to_owned(),
    };
    let slug = slugify(title);
    let short_id = &id[..id.len().min(6)];
    for name in [format!("orx/{slug}"), format!("orx/{slug}-{short_id}")] {
        if !is_experiment_branch(&name) {
            continue;
        }
        let created = git(folder)
            .args(["branch", "--end-of-options", &name, &start])
            .output();
        if created.is_ok_and(|out| out.status.success()) {
            return Some(name);
        }
    }
    tracing::warn!(folder = %folder.display(), start, "could not create research experiment branch");
    None
}

fn validate_folder(state: &AppState, raw: &str) -> Result<std::path::PathBuf> {
    crate::build_project_source::validate_folder(
        raw,
        &state.config().data_dir,
        dirs::home_dir().as_deref(),
    )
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
    let now = now_iso();
    let id: String = sqlx::query_scalar(
        "INSERT INTO research_projects (id, name, path, default_branch, primary_metric, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6) \
         ON CONFLICT(path) DO UPDATE SET name = excluded.name, updated_at = excluded.updated_at \
         RETURNING id",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&name)
    .bind(folder.to_string_lossy().as_ref())
    .bind(branch)
    .bind(primary_metric)
    .bind(now)
    .fetch_one(state.pool().as_ref())
    .await?;
    Ok(Json(load_project(state.pool().as_ref(), &id).await?))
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
    sqlx::query(
        "UPDATE research_projects SET name = ?1, primary_metric = ?2, updated_at = ?3 WHERE id = ?4",
    )
    .bind(name)
    .bind(metric)
    .bind(now_iso())
    .bind(&id)
    .execute(state.pool().as_ref())
    .await?;
    Ok(Json(load_project(state.pool().as_ref(), &id).await?))
}

pub async fn delete_project(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_research_enabled(&state)?;
    let missions: Vec<String> =
        sqlx::query_scalar("SELECT mission_id FROM research_experiments WHERE project_id = ?1")
            .bind(&id)
            .fetch_all(state.pool().as_ref())
            .await?;
    for mission in missions {
        rushdino_agent::mission_folders::retire(state.pool().as_ref(), &mission).await?;
    }
    let res = sqlx::query("DELETE FROM research_projects WHERE id = ?1")
        .bind(&id)
        .execute(state.pool().as_ref())
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound(format!(
            "unknown research project: {id}"
        )));
    }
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
        ensure_project_free(&state, &project.id, None).await?;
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
    let now = now_iso();
    sqlx::query(
        "INSERT INTO research_experiments (id, project_id, parent_id, title, hypothesis, command, \
         base_branch, branch_name, conversation_id, mission_id, status, summary, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'planned', '', ?11, ?11)",
    )
    .bind(&id)
    .bind(&project.id)
    .bind(parent.as_ref().map(|p| p.id.as_str()))
    .bind(&title)
    .bind(payload.hypothesis.as_deref().map(str::trim).unwrap_or(""))
    .bind(payload.command.as_deref().map(str::trim).unwrap_or(""))
    .bind(&base_branch)
    .bind(&branch_name)
    .bind(&conversation.id)
    .bind(format!("research-{id}"))
    .bind(&now)
    .execute(state.pool().as_ref())
    .await?;
    touch_project(state.pool().as_ref(), &project.id).await?;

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
    let mission: Option<String> =
        sqlx::query_scalar("SELECT mission_id FROM research_experiments WHERE id = ?1")
            .bind(&id)
            .fetch_optional(state.pool().as_ref())
            .await?;
    let Some(mission) = mission else {
        return Err(AppError::NotFound(format!(
            "unknown research experiment: {id}"
        )));
    };
    rushdino_agent::mission_folders::retire(state.pool().as_ref(), &mission).await?;
    sqlx::query("DELETE FROM research_experiments WHERE id = ?1")
        .bind(&id)
        .execute(state.pool().as_ref())
        .await?;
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

/// Refuses with `experiment_busy` while another experiment in the project is working: a run on its
/// conversation is active, a teammate is working a task on its mission, or such a task waits for
/// Main or an inbox-enabled teammate. A task left for a teammate who cannot take it never blocks.
async fn ensure_project_free(
    state: &AppState,
    project_id: &str,
    except: Option<&str>,
) -> Result<()> {
    let pool = state.pool();
    let rows = sqlx::query(
        "SELECT id, title, conversation_id, mission_id FROM research_experiments WHERE project_id = ?1",
    )
    .bind(project_id)
    .fetch_all(pool.as_ref())
    .await?;
    let engine = state.engine().ok();
    let takes_tasks = |agent: &str| {
        agent == rushdino_agent::agent_manager::MAIN_BOT_ID
            || engine.as_ref().is_some_and(|engine| {
                engine
                    .agent_manager()
                    .get(agent)
                    .is_some_and(|teammate| teammate.inbox_enabled)
            })
    };
    for row in rows {
        let id: String = row.get("id");
        if except == Some(id.as_str()) {
            continue;
        }
        let open: Vec<(String, String)> = sqlx::query_as(
            "SELECT to_agent, state FROM agent_messages \
             WHERE mission_id = ?1 AND state IN ('pending', 'processing')",
        )
        .bind(row.get::<String, _>("mission_id"))
        .fetch_all(pool.as_ref())
        .await?;
        let mut busy = open
            .iter()
            .any(|(to, st)| st == "processing" || takes_tasks(to));
        if !busy {
            let runs = state
                .runtime
                .agent_runtime()
                .list_runs(RunListFilter {
                    conversation_id: Some(row.get("conversation_id")),
                    limit: 20,
                    ..Default::default()
                })
                .await?;
            busy = runs.iter().any(|run| is_active_run(run.state));
        }
        if busy {
            let title: String = row.get("title");
            return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "experiment_busy",
                message: format!(
                    "experiment `{title}` is still running in this project; wait for it or stop it first"
                ),
            });
        }
    }
    Ok(())
}

/// Starts Main on the experiment's conversation and mission, fenced to the project folder. Refuses
/// while another experiment in the same project has an active run.
async fn send_to_main(state: &AppState, id: &str, message: &str) -> Result<Value> {
    let experiment = load_experiment(state, id).await?;
    let project = load_project(state.pool().as_ref(), &experiment.project_id).await?;
    ensure_project_free(state, &project.id, Some(&experiment.id)).await?;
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
    if experiment.status == "planned" {
        sqlx::query(
            "UPDATE research_experiments SET status = 'running', updated_at = ?1 WHERE id = ?2",
        )
        .bind(now_iso())
        .bind(id)
        .execute(state.pool().as_ref())
        .await?;
    }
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
    sqlx::query("UPDATE research_experiments SET updated_at = ?1 WHERE id = ?2")
        .bind(now_iso())
        .bind(&id)
        .execute(state.pool().as_ref())
        .await?;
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
    let res = sqlx::query("DELETE FROM research_papers WHERE id = ?1")
        .bind(&id)
        .execute(state.pool().as_ref())
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("unknown research paper: {id}")));
    }
    Ok(Json(json!({ "deleted": true, "id": id })))
}
