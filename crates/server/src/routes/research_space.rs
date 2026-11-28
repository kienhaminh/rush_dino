//! Routes for the Research Space (`builtin:research`): projects, experiment branches, Main-led
//! experiment turns and the runs, metrics and papers bots record (docs/features/research.md).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use axum::{
    extract::{Path as AxumPath, Query, State},
    Json,
};
use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use rushdino_agent::{
    conversation::ConversationManager, AgentMessage, AgentMessageStore, RunListFilter,
};
use rushdino_common::{
    commands::CommandStatus, error::RefusalKind, models::LOCAL_CONVERSATION_OWNER_ID, AppError,
    Result,
};

use crate::state::AppState;

const RESEARCH_SPACE_ID: &str = "research";
const EXPERIMENT_STATUSES: &[&str] = &["planned", "running", "done", "failed", "frozen"];
const RUN_STATUSES: &[&str] = &["queued", "running", "done", "failed", "oom", "cancelled"];
const MAX_METRICS: usize = 16;
const MAX_SERIES: usize = 2000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResearchProject {
    pub id: String,
    pub name: String,
    pub path: String,
    pub default_branch: String,
    pub primary_metric: String,
    pub experiment_count: i64,
    pub live_run_count: i64,
    pub paper_count: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResearchExperiment {
    pub id: String,
    pub project_id: String,
    pub parent_id: Option<String>,
    pub title: String,
    pub hypothesis: String,
    pub command: String,
    pub base_branch: String,
    pub branch_name: Option<String>,
    pub conversation_id: String,
    pub mission_id: String,
    pub status: String,
    pub summary: String,
    /// Metrics of the latest run that has any.
    pub metrics: BTreeMap<String, f64>,
    pub run_count: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_run_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_run_state: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResearchRun {
    pub id: String,
    pub experiment_id: String,
    pub label: String,
    pub backend: String,
    pub status: String,
    pub sessions_done: i64,
    pub sessions_total: Option<i64>,
    pub metrics: BTreeMap<String, f64>,
    pub series: Vec<f64>,
    pub created_at: String,
    pub updated_at: String,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResearchPaper {
    pub id: String,
    pub project_id: String,
    pub experiment_id: Option<String>,
    pub title: String,
    pub source: String,
    pub url: Option<String>,
    pub quote: String,
    pub created_at: String,
}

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

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateExperimentRequest {
    pub title: Option<String>,
    pub status: Option<String>,
    pub hypothesis: Option<String>,
    pub command: Option<String>,
    pub summary: Option<String>,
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

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunInput {
    pub label: Option<String>,
    pub backend: Option<String>,
    pub status: Option<String>,
    pub sessions_done: Option<i64>,
    pub sessions_total: Option<i64>,
    /// Merged into the run's metrics; a name mapped to `null` is removed.
    pub metrics: Option<BTreeMap<String, Option<f64>>>,
    /// Replaces the run's primary-metric series.
    pub series: Option<Vec<f64>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatePaperRequest {
    pub title: String,
    pub source: Option<String>,
    pub url: Option<String>,
    pub quote: Option<String>,
    pub experiment_id: Option<String>,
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

fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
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

/// A short single-line label (run label, backend, metric name, source line).
fn short_label(raw: &str, field: &str, max: usize) -> Result<String> {
    let value = raw.trim();
    if value.is_empty() || value.chars().count() > max || value.chars().any(char::is_control) {
        return Err(AppError::Validation(format!(
            "{field} must be 1-{max} characters on one line"
        )));
    }
    Ok(value.to_owned())
}

fn checked_status(raw: &str, allowed: &[&str], kind: &str) -> Result<String> {
    let value = raw.trim().to_ascii_lowercase();
    if allowed.contains(&value.as_str()) {
        Ok(value)
    } else {
        Err(AppError::Validation(format!(
            "invalid {kind} status `{value}`; use one of {}",
            allowed.join(", ")
        )))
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

fn parse_metrics(raw: &str) -> BTreeMap<String, f64> {
    serde_json::from_str(raw).unwrap_or_default()
}

fn parse_series(raw: &str) -> Vec<f64> {
    serde_json::from_str(raw).unwrap_or_default()
}

fn validate_folder(state: &AppState, raw: &str) -> Result<std::path::PathBuf> {
    crate::build_project_source::validate_folder(
        raw,
        &state.config().data_dir,
        dirs::home_dir().as_deref(),
    )
}

pub(crate) async fn load_projects(
    pool: &sqlx::SqlitePool,
    id: Option<&str>,
) -> Result<Vec<ResearchProject>> {
    let rows = sqlx::query(
        "SELECT p.id, p.name, p.path, p.default_branch, p.primary_metric, p.created_at, p.updated_at, \
         (SELECT COUNT(*) FROM research_experiments e WHERE e.project_id = p.id) AS experiment_count, \
         (SELECT COUNT(*) FROM research_runs r JOIN research_experiments e ON e.id = r.experiment_id \
          WHERE e.project_id = p.id AND r.status IN ('queued', 'running')) AS live_run_count, \
         (SELECT COUNT(*) FROM research_papers pp WHERE pp.project_id = p.id) AS paper_count \
         FROM research_projects p WHERE (?1 IS NULL OR p.id = ?1) \
         ORDER BY p.updated_at DESC, p.id ASC",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| ResearchProject {
            id: row.get("id"),
            name: row.get("name"),
            path: row.get("path"),
            default_branch: row.get("default_branch"),
            primary_metric: row.get("primary_metric"),
            experiment_count: row.get("experiment_count"),
            live_run_count: row.get("live_run_count"),
            paper_count: row.get("paper_count"),
            created_at: row.get("created_at"),
            updated_at: row.get("updated_at"),
        })
        .collect())
}

async fn load_project(pool: &sqlx::SqlitePool, id: &str) -> Result<ResearchProject> {
    load_projects(pool, Some(id))
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| AppError::NotFound(format!("unknown research project: {id}")))
}

async fn active_runs_map_from(
    runtime: &rushdino_agent::AgentRuntime,
) -> HashMap<String, (String, String)> {
    let Ok(runs) = runtime
        .list_runs(RunListFilter {
            limit: 100,
            ..Default::default()
        })
        .await
    else {
        return HashMap::new();
    };
    let mut map = HashMap::new();
    for run in runs {
        if is_active_run(run.state) {
            if let Some(conversation_id) = run.conversation_id {
                map.entry(conversation_id)
                    .or_insert_with(|| (run.id, format!("{:?}", run.state).to_ascii_lowercase()));
            }
        }
    }
    map
}

const EXPERIMENT_COLUMNS: &str = "e.id, e.project_id, e.parent_id, e.title, e.hypothesis, \
    e.command, e.base_branch, e.branch_name, e.conversation_id, e.mission_id, e.status, e.summary, \
    e.created_at, e.updated_at, \
    (SELECT COUNT(*) FROM research_runs r WHERE r.experiment_id = e.id) AS run_count, \
    (SELECT r.metrics FROM research_runs r WHERE r.experiment_id = e.id AND r.metrics <> '{}' \
     ORDER BY r.created_at DESC, r.rowid DESC LIMIT 1) AS latest_metrics";

fn map_experiment(
    row: sqlx::sqlite::SqliteRow,
    active: &HashMap<String, (String, String)>,
) -> ResearchExperiment {
    let conversation_id: String = row.get("conversation_id");
    let run = active.get(&conversation_id);
    let metrics: Option<String> = row.get("latest_metrics");
    ResearchExperiment {
        id: row.get("id"),
        project_id: row.get("project_id"),
        parent_id: row.get("parent_id"),
        title: row.get("title"),
        hypothesis: row.get("hypothesis"),
        command: row.get("command"),
        base_branch: row.get("base_branch"),
        branch_name: row.get("branch_name"),
        mission_id: row.get("mission_id"),
        status: row.get("status"),
        summary: row.get("summary"),
        metrics: metrics.as_deref().map(parse_metrics).unwrap_or_default(),
        run_count: row.get("run_count"),
        active_run_id: run.map(|(id, _)| id.clone()),
        active_run_state: run.map(|(_, st)| st.clone()),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
        conversation_id,
    }
}

pub(crate) async fn list_experiment_rows_from(
    pool: &sqlx::SqlitePool,
    runtime: &rushdino_agent::AgentRuntime,
    project_id: Option<&str>,
    status: Option<&str>,
) -> Result<Vec<ResearchExperiment>> {
    let status = status
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| checked_status(s, EXPERIMENT_STATUSES, "experiment"))
        .transpose()?;
    let rows = sqlx::query(&format!(
        "SELECT {EXPERIMENT_COLUMNS} FROM research_experiments e \
         WHERE (?1 IS NULL OR e.project_id = ?1) AND (?2 IS NULL OR e.status = ?2) \
         ORDER BY e.created_at ASC, e.id ASC"
    ))
    .bind(project_id.filter(|s| !s.trim().is_empty()))
    .bind(status.as_deref())
    .fetch_all(pool)
    .await?;
    let active = active_runs_map_from(runtime).await;
    Ok(rows
        .into_iter()
        .map(|row| map_experiment(row, &active))
        .collect())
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

async fn load_experiment_in(
    pool: &sqlx::SqlitePool,
    runtime: &rushdino_agent::AgentRuntime,
    id: &str,
) -> Result<ResearchExperiment> {
    let row = sqlx::query(&format!(
        "SELECT {EXPERIMENT_COLUMNS} FROM research_experiments e WHERE e.id = ?1"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("unknown research experiment: {id}")))?;
    let active = active_runs_map_from(runtime).await;
    Ok(map_experiment(row, &active))
}

async fn load_experiment(state: &AppState, id: &str) -> Result<ResearchExperiment> {
    load_experiment_in(
        state.pool().as_ref(),
        state.runtime.agent_runtime().as_ref(),
        id,
    )
    .await
}

fn map_run(row: sqlx::sqlite::SqliteRow) -> ResearchRun {
    ResearchRun {
        id: row.get("id"),
        experiment_id: row.get("experiment_id"),
        label: row.get("label"),
        backend: row.get("backend"),
        status: row.get("status"),
        sessions_done: row.get("sessions_done"),
        sessions_total: row.get("sessions_total"),
        metrics: parse_metrics(&row.get::<String, _>("metrics")),
        series: parse_series(&row.get::<String, _>("series")),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
        finished_at: row.get("finished_at"),
    }
}

const RUN_COLUMNS: &str = "r.id, r.experiment_id, r.label, r.backend, r.status, r.sessions_done, \
    r.sessions_total, r.metrics, r.series, r.created_at, r.updated_at, r.finished_at";

async fn load_run(pool: &sqlx::SqlitePool, id: &str) -> Result<ResearchRun> {
    sqlx::query(&format!(
        "SELECT {RUN_COLUMNS} FROM research_runs r WHERE r.id = ?1"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await?
    .map(map_run)
    .ok_or_else(|| AppError::NotFound(format!("unknown research run: {id}")))
}

async fn list_runs(
    pool: &sqlx::SqlitePool,
    project_id: Option<&str>,
    experiment_id: Option<&str>,
) -> Result<Vec<ResearchRun>> {
    let rows = sqlx::query(&format!(
        "SELECT {RUN_COLUMNS} FROM research_runs r \
         JOIN research_experiments e ON e.id = r.experiment_id \
         WHERE (?1 IS NULL OR e.project_id = ?1) AND (?2 IS NULL OR r.experiment_id = ?2) \
         ORDER BY r.created_at DESC, r.rowid DESC LIMIT 200"
    ))
    .bind(project_id)
    .bind(experiment_id)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(map_run).collect())
}

async fn list_papers(
    pool: &sqlx::SqlitePool,
    project_id: Option<&str>,
    experiment_id: Option<&str>,
) -> Result<Vec<ResearchPaper>> {
    let rows = sqlx::query(
        "SELECT id, project_id, experiment_id, title, source, url, quote, created_at \
         FROM research_papers WHERE (?1 IS NULL OR project_id = ?1) \
         AND (?2 IS NULL OR experiment_id = ?2) ORDER BY created_at DESC, rowid DESC LIMIT 200",
    )
    .bind(project_id)
    .bind(experiment_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| ResearchPaper {
            id: row.get("id"),
            project_id: row.get("project_id"),
            experiment_id: row.get("experiment_id"),
            title: row.get("title"),
            source: row.get("source"),
            url: row.get("url"),
            quote: row.get("quote"),
            created_at: row.get("created_at"),
        })
        .collect())
}

async fn touch_project(pool: &sqlx::SqlitePool, id: &str) -> Result<()> {
    sqlx::query("UPDATE research_projects SET updated_at = ?1 WHERE id = ?2")
        .bind(now_iso())
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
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

pub(crate) async fn get_project_detail(
    pool: &sqlx::SqlitePool,
    runtime: &rushdino_agent::AgentRuntime,
    id: &str,
) -> Result<Value> {
    let project = load_project(pool, id).await?;
    let experiments = list_experiment_rows_from(pool, runtime, Some(id), None).await?;
    let runs = list_runs(pool, Some(id), None).await?;
    let papers = list_papers(pool, Some(id), None).await?;
    Ok(json!({
        "project": project,
        "experiments": experiments,
        "runs": runs,
        "papers": papers,
    }))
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

pub(crate) async fn get_experiment_detail(
    pool: &Arc<sqlx::SqlitePool>,
    runtime: &rushdino_agent::AgentRuntime,
    id: &str,
) -> Result<Value> {
    let experiment = load_experiment_in(pool.as_ref(), runtime, id).await?;
    let project = load_project(pool.as_ref(), &experiment.project_id).await?;
    let parent = match experiment.parent_id.as_deref() {
        Some(parent_id) => Some(load_experiment_in(pool.as_ref(), runtime, parent_id).await?),
        None => None,
    };
    let runs = list_runs(pool.as_ref(), None, Some(id)).await?;
    let papers = list_papers(pool.as_ref(), None, Some(id)).await?;
    let team_messages: Vec<AgentMessage> = AgentMessageStore::new(pool.clone())
        .list_for_chat_or_mission(&experiment.conversation_id, &experiment.mission_id, 100)
        .await?;
    Ok(json!({
        "experiment": experiment,
        "project": project,
        "parent": parent,
        "runs": runs,
        "papers": papers,
        "teamMessages": team_messages,
    }))
}

pub(crate) async fn update_experiment_row(
    pool: &sqlx::SqlitePool,
    runtime: &rushdino_agent::AgentRuntime,
    id: &str,
    payload: UpdateExperimentRequest,
) -> Result<ResearchExperiment> {
    let current = load_experiment_in(pool, runtime, id).await?;
    let title = match payload.title.as_deref() {
        Some(title) => short_label(title, "experiment title", 160)?,
        None => current.title,
    };
    let status = match payload.status.as_deref() {
        Some(status) => checked_status(status, EXPERIMENT_STATUSES, "experiment")?,
        None => current.status,
    };
    let text = |value: Option<&str>, fallback: String| {
        value.map(|v| v.trim().to_owned()).unwrap_or(fallback)
    };
    sqlx::query(
        "UPDATE research_experiments SET title = ?1, status = ?2, hypothesis = ?3, command = ?4, \
         summary = ?5, updated_at = ?6 WHERE id = ?7",
    )
    .bind(title)
    .bind(status)
    .bind(text(payload.hypothesis.as_deref(), current.hypothesis))
    .bind(text(payload.command.as_deref(), current.command))
    .bind(text(payload.summary.as_deref(), current.summary))
    .bind(now_iso())
    .bind(id)
    .execute(pool)
    .await?;
    load_experiment_in(pool, runtime, id).await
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

fn is_active_run(state: rushdino_agent::RunState) -> bool {
    matches!(
        state,
        rushdino_agent::RunState::Queued
            | rushdino_agent::RunState::Running
            | rushdino_agent::RunState::AwaitingApproval
            | rushdino_agent::RunState::AwaitingInput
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

struct RunFields {
    backend: String,
    status: String,
    sessions_done: i64,
    sessions_total: Option<i64>,
    metrics: BTreeMap<String, f64>,
    series: Vec<f64>,
}

fn apply_run_input(mut fields: RunFields, input: RunInput) -> Result<RunFields> {
    if let Some(backend) = input.backend.as_deref() {
        fields.backend = short_label(backend, "backend", 40)?.to_ascii_lowercase();
    }
    if let Some(status) = input.status.as_deref() {
        fields.status = checked_status(status, RUN_STATUSES, "run")?;
    }
    if let Some(done) = input.sessions_done {
        if done < 0 {
            return Err(AppError::Validation(
                "sessions done cannot be negative".into(),
            ));
        }
        fields.sessions_done = done;
    }
    if let Some(total) = input.sessions_total {
        if total < 1 {
            return Err(AppError::Validation(
                "sessions total must be at least 1".into(),
            ));
        }
        fields.sessions_total = Some(total);
    }
    for (name, value) in input.metrics.unwrap_or_default() {
        let name = short_label(&name, "metric name", 40)?;
        match value {
            Some(value) if value.is_finite() => {
                fields.metrics.insert(name, value);
            }
            Some(_) => {
                return Err(AppError::Validation(format!(
                    "metric `{name}` must be a finite number"
                )))
            }
            None => {
                fields.metrics.remove(&name);
            }
        }
    }
    if fields.metrics.len() > MAX_METRICS {
        return Err(AppError::Validation(format!(
            "a run keeps at most {MAX_METRICS} metrics"
        )));
    }
    if let Some(series) = input.series {
        if series.len() > MAX_SERIES || series.iter().any(|v| !v.is_finite()) {
            return Err(AppError::Validation(format!(
                "series must be at most {MAX_SERIES} finite numbers"
            )));
        }
        fields.series = series;
    }
    Ok(fields)
}

fn is_finished(status: &str) -> bool {
    !matches!(status, "queued" | "running")
}

pub(crate) async fn create_run_row(
    pool: &sqlx::SqlitePool,
    runtime: &rushdino_agent::AgentRuntime,
    id: &str,
    payload: RunInput,
) -> Result<ResearchRun> {
    let experiment = load_experiment_in(pool, runtime, id).await?;
    let label = match payload.label.as_deref() {
        Some(label) => short_label(label, "run label", 40)?,
        None => {
            let count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM research_runs r JOIN research_experiments e \
                 ON e.id = r.experiment_id WHERE e.project_id = ?1",
            )
            .bind(&experiment.project_id)
            .fetch_one(pool)
            .await?;
            format!("r-{:04}", count + 1)
        }
    };
    let fields = apply_run_input(
        RunFields {
            backend: "local".into(),
            status: "running".into(),
            sessions_done: 0,
            sessions_total: None,
            metrics: BTreeMap::new(),
            series: Vec::new(),
        },
        payload,
    )?;
    let run_id = Uuid::new_v4().to_string();
    let now = now_iso();
    sqlx::query(
        "INSERT INTO research_runs (id, experiment_id, label, backend, status, sessions_done, \
         sessions_total, metrics, series, created_at, updated_at, finished_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10, ?11)",
    )
    .bind(&run_id)
    .bind(&experiment.id)
    .bind(label)
    .bind(&fields.backend)
    .bind(&fields.status)
    .bind(fields.sessions_done)
    .bind(fields.sessions_total)
    .bind(serde_json::to_string(&fields.metrics).unwrap_or_else(|_| "{}".into()))
    .bind(serde_json::to_string(&fields.series).unwrap_or_else(|_| "[]".into()))
    .bind(&now)
    .bind(is_finished(&fields.status).then_some(&now))
    .execute(pool)
    .await?;
    touch_project(pool, &experiment.project_id).await?;
    load_run(pool, &run_id).await
}

pub(crate) async fn update_run_row(
    pool: &sqlx::SqlitePool,
    id: &str,
    payload: RunInput,
) -> Result<ResearchRun> {
    let current = load_run(pool, id).await?;
    let label = match payload.label.as_deref() {
        Some(label) => short_label(label, "run label", 40)?,
        None => current.label.clone(),
    };
    let fields = apply_run_input(
        RunFields {
            backend: current.backend,
            status: current.status.clone(),
            sessions_done: current.sessions_done,
            sessions_total: current.sessions_total,
            metrics: current.metrics,
            series: current.series,
        },
        payload,
    )?;
    let now = now_iso();
    let finished_at = if is_finished(&fields.status) {
        current.finished_at.or(Some(now.clone()))
    } else {
        None
    };
    sqlx::query(
        "UPDATE research_runs SET label = ?1, backend = ?2, status = ?3, sessions_done = ?4, \
         sessions_total = ?5, metrics = ?6, series = ?7, updated_at = ?8, finished_at = ?9 \
         WHERE id = ?10",
    )
    .bind(label)
    .bind(&fields.backend)
    .bind(&fields.status)
    .bind(fields.sessions_done)
    .bind(fields.sessions_total)
    .bind(serde_json::to_string(&fields.metrics).unwrap_or_else(|_| "{}".into()))
    .bind(serde_json::to_string(&fields.series).unwrap_or_else(|_| "[]".into()))
    .bind(&now)
    .bind(finished_at)
    .bind(id)
    .execute(pool)
    .await?;
    load_run(pool, id).await
}

pub(crate) async fn create_paper_row(
    pool: &sqlx::SqlitePool,
    runtime: &rushdino_agent::AgentRuntime,
    project_id: &str,
    payload: CreatePaperRequest,
) -> Result<ResearchPaper> {
    let project = load_project(pool, project_id).await?;
    let title = short_label(&payload.title, "paper title", 300)?;
    let source = match payload
        .source
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(source) => short_label(source, "paper source", 120)?,
        None => String::new(),
    };
    let url = match payload
        .url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(url) => {
            let lower = url.to_ascii_lowercase();
            if !(lower.starts_with("https://") || lower.starts_with("http://"))
                || url.len() > 2000
                || url.chars().any(|c| c.is_control() || c.is_whitespace())
            {
                return Err(AppError::Validation(
                    "paper url must be an http:// or https:// link".into(),
                ));
            }
            Some(url.to_owned())
        }
        None => None,
    };
    let quote = payload.quote.as_deref().map(str::trim).unwrap_or("");
    if quote.chars().count() > 2000 {
        return Err(AppError::Validation(
            "paper quote must be at most 2000 characters".into(),
        ));
    }
    let experiment_id = match payload
        .experiment_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(experiment_id) => {
            let experiment = load_experiment_in(pool, runtime, experiment_id).await?;
            if experiment.project_id != project.id {
                return Err(AppError::Validation(
                    "the experiment belongs to another project".into(),
                ));
            }
            Some(experiment.id)
        }
        None => None,
    };
    let id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO research_papers (id, project_id, experiment_id, title, source, url, quote, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )
    .bind(&id)
    .bind(&project.id)
    .bind(&experiment_id)
    .bind(&title)
    .bind(&source)
    .bind(&url)
    .bind(quote)
    .bind(now_iso())
    .execute(pool)
    .await?;
    touch_project(pool, &project.id).await?;
    list_papers(pool, Some(&project.id), None)
        .await?
        .into_iter()
        .find(|paper| paper.id == id)
        .ok_or_else(|| AppError::NotFound(format!("unknown research paper: {id}")))
}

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

#[cfg(test)]
mod tests {
    use super::*;

    fn fields() -> RunFields {
        RunFields {
            backend: "local".into(),
            status: "running".into(),
            sessions_done: 0,
            sessions_total: None,
            metrics: BTreeMap::from([("success".to_owned(), 50.0)]),
            series: vec![],
        }
    }

    #[test]
    fn run_input_merges_metrics_and_removes_null_ones() {
        let input = RunInput {
            backend: Some("Modal".into()),
            status: Some("done".into()),
            metrics: Some(BTreeMap::from([
                ("success".to_owned(), None),
                ("questions".to_owned(), Some(1.8)),
            ])),
            series: Some(vec![50.0, 60.0]),
            ..Default::default()
        };
        let out = apply_run_input(fields(), input).unwrap();
        assert_eq!(out.backend, "modal");
        assert_eq!(out.status, "done");
        assert_eq!(out.metrics, BTreeMap::from([("questions".to_owned(), 1.8)]));
        assert_eq!(out.series, vec![50.0, 60.0]);
    }

    #[test]
    fn run_input_refuses_bad_values() {
        let bad_status = RunInput {
            status: Some("exploded".into()),
            ..Default::default()
        };
        assert!(apply_run_input(fields(), bad_status).is_err());
        let bad_series = RunInput {
            series: Some(vec![f64::NAN]),
            ..Default::default()
        };
        assert!(apply_run_input(fields(), bad_series).is_err());
        let bad_name = RunInput {
            metrics: Some(BTreeMap::from([("a\nb".to_owned(), Some(1.0))])),
            ..Default::default()
        };
        assert!(apply_run_input(fields(), bad_name).is_err());
    }
}
