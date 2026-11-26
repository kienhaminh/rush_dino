//! Routes for the Space Build (`builtin:build`) session-driven multi-bot workspace.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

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
    conversation::ConversationManager,
    persist_teammate_async,
    AgentMessage, AgentMessageStore, BotTask, BotTaskStore, PersistTeammateInput, RunListFilter,
};
use rushdino_common::{
    commands::CommandStatus, error::RefusalKind, models::LOCAL_CONVERSATION_OWNER_ID, AppError,
    Result,
};

use super::agents::offline_agent_manager;
use crate::state::AppState;

const BUILD_SPACE_ID: &str = "build";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BuildSessionMode {
    #[default]
    AutoRun,
    ConfirmPlan,
}

impl BuildSessionMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::AutoRun => "auto_run",
            Self::ConfirmPlan => "confirm_plan",
        }
    }

    fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto_run" | "autorun" | "auto-run" => Ok(Self::AutoRun),
            "confirm_plan" | "confirmplan" | "confirm-plan" => Ok(Self::ConfirmPlan),
            other => Err(AppError::Validation(format!(
                "invalid build session mode: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BuildSessionStatus {
    #[default]
    Intake,
    Analyzing,
    Planning,
    Building,
    Reviewing,
    WaitingUser,
    Done,
    Blocked,
}

impl BuildSessionStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Intake => "intake",
            Self::Analyzing => "analyzing",
            Self::Planning => "planning",
            Self::Building => "building",
            Self::Reviewing => "reviewing",
            Self::WaitingUser => "waiting_user",
            Self::Done => "done",
            Self::Blocked => "blocked",
        }
    }

    fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "intake" => Ok(Self::Intake),
            "analyzing" => Ok(Self::Analyzing),
            "planning" => Ok(Self::Planning),
            "building" => Ok(Self::Building),
            "reviewing" => Ok(Self::Reviewing),
            "waiting_user" | "waiting-user" => Ok(Self::WaitingUser),
            "done" => Ok(Self::Done),
            "blocked" => Ok(Self::Blocked),
            other => Err(AppError::Validation(format!(
                "invalid build session status: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildRepo {
    pub id: String,
    pub name: String,
    pub path: String,
    pub default_branch: String,
    pub description: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildTaskCounts {
    pub total: usize,
    pub backlog: usize,
    pub in_progress: usize,
    pub review: usize,
    pub blocked: usize,
    pub done: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildSession {
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo_id: Option<String>,
    pub repo_path: String,
    pub base_branch: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch_name: Option<String>,
    pub conversation_id: String,
    pub mission_id: String,
    pub mode: BuildSessionMode,
    pub status: BuildSessionStatus,
    pub summary: String,
    pub task_counts: BuildTaskCounts,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_run_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_run_state: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterRepoRequest {
    pub path: String,
    pub name: Option<String>,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListSessionsQuery {
    pub status: Option<String>,
    pub repo_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSessionRequest {
    pub title: String,
    pub repo_id: Option<String>,
    pub repo_path: Option<String>,
    pub mode: Option<String>,
    pub initial_message: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSessionRequest {
    pub title: Option<String>,
    pub mode: Option<String>,
    pub status: Option<String>,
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
pub struct SendSessionMessageRequest {
    pub message: String,
    pub mode: Option<String>,
    pub steering: Option<SteeringInput>,
}

fn require_build_enabled(state: &AppState) -> Result<()> {
    let enabled = state
        .runtime
        .spaces()
        .is_some_and(|spaces| spaces.is_enabled(BUILD_SPACE_ID));
    if !enabled {
        return Err(AppError::Refused {
            kind: RefusalKind::Conflict,
            code: "space_disabled",
            message: "space `build` is off".into(),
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
        "session".to_owned()
    } else {
        trimmed
    }
}

fn git_stdout(repo: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git").arg("-C").arg(repo).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

fn detect_default_branch(repo: &Path) -> String {
    git_stdout(repo, &["rev-parse", "--abbrev-ref", "HEAD"])
        .filter(|b| b != "HEAD")
        .unwrap_or_else(|| "main".to_owned())
}

fn prepare_session_branch(repo_path: &str, title: &str, session_id: &str) -> (String, Option<String>) {
    let path = Path::new(repo_path);
    if repo_path.trim().is_empty() || !path.is_dir() {
        return ("main".to_owned(), None);
    }
    if git_stdout(path, &["rev-parse", "--is-inside-work-tree"]).as_deref() != Some("true") {
        return ("main".to_owned(), None);
    }
    let base_branch = detect_default_branch(path);
    let short_id = &session_id[..session_id.len().min(6)];
    let branch_name = format!("build/{}-{short_id}", slugify(title));

    let created = Command::new("git")
        .arg("-C")
        .arg(path)
        .args(["checkout", "-b", &branch_name])
        .output();
    match created {
        Ok(out) if out.status.success() => (base_branch, Some(branch_name)),
        _ => {
            let switched = Command::new("git")
                .arg("-C")
                .arg(path)
                .args(["checkout", &branch_name])
                .output();
            if switched.is_ok_and(|out| out.status.success()) {
                (base_branch, Some(branch_name))
            } else {
                tracing::warn!(repo = %path.display(), branch = %branch_name, "could not create build session branch; continuing on current HEAD");
                (base_branch, None)
            }
        }
    }
}

fn map_repo(row: sqlx::sqlite::SqliteRow) -> BuildRepo {
    BuildRepo {
        id: row.get("id"),
        name: row.get("name"),
        path: row.get("path"),
        default_branch: row.get("default_branch"),
        description: row.get("description"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    }
}

fn counts_for_session(tasks: &[BotTask], session_id: &str) -> BuildTaskCounts {
    let tag = format!("build:{session_id}");
    let mut counts = BuildTaskCounts::default();
    for task in tasks {
        if !task.labels.iter().any(|l| l == &tag) {
            continue;
        }
        counts.total += 1;
        match task.status {
            rushdino_agent::BotTaskStatus::Backlog => counts.backlog += 1,
            rushdino_agent::BotTaskStatus::InProgress => counts.in_progress += 1,
            rushdino_agent::BotTaskStatus::Review => counts.review += 1,
            rushdino_agent::BotTaskStatus::Blocked => counts.blocked += 1,
            rushdino_agent::BotTaskStatus::Done => counts.done += 1,
        }
    }
    counts
}

fn map_session(
    row: sqlx::sqlite::SqliteRow,
    tasks: &[BotTask],
    runs_by_conv: &HashMap<String, (String, String)>,
) -> Result<BuildSession> {
    let id: String = row.get("id");
    let conversation_id: String = row.get("conversation_id");
    let mode_raw: String = row.get("mode");
    let status_raw: String = row.get("status");
    let active = runs_by_conv.get(&conversation_id);
    Ok(BuildSession {
        task_counts: counts_for_session(tasks, &id),
        active_run_id: active.map(|(rid, _)| rid.clone()),
        active_run_state: active.map(|(_, st)| st.clone()),
        id,
        title: row.get("title"),
        repo_id: row.get("repo_id"),
        repo_path: row.get("repo_path"),
        base_branch: row.get("base_branch"),
        branch_name: row.get("branch_name"),
        conversation_id,
        mission_id: row.get("mission_id"),
        mode: BuildSessionMode::parse(&mode_raw)?,
        status: BuildSessionStatus::parse(&status_raw)?,
        summary: row.get("summary"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    })
}

async fn active_runs_map(state: &AppState) -> HashMap<String, (String, String)> {
    let Ok(runs) = state
        .runtime
        .agent_runtime()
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
        if matches!(
            run.state,
            rushdino_agent::RunState::Queued
                | rushdino_agent::RunState::Running
                | rushdino_agent::RunState::AwaitingApproval
                | rushdino_agent::RunState::AwaitingInput
        ) {
            if let Some(conv_id) = run.conversation_id {
                map.entry(conv_id)
                    .or_insert_with(|| (run.id, format!("{:?}", run.state).to_ascii_lowercase()));
            }
        }
    }
    map
}

fn build_session_prompt(session: &BuildSession, user_message: &str) -> String {
    let repo_label = if session.repo_path.trim().is_empty() {
        "(workspace default)".to_owned()
    } else {
        session.repo_path.clone()
    };
    let branch_label = session
        .branch_name
        .clone()
        .unwrap_or_else(|| session.base_branch.clone());
    format!(
        "[Build Session: {id} | Repo: {repo} | Branch: {branch} | Mode: {mode} | Mission: {mission} | Board label: build:{id}]\n\n{msg}",
        id = session.id,
        repo = repo_label,
        branch = branch_label,
        mode = session.mode.as_str(),
        mission = session.mission_id,
        msg = user_message.trim(),
    )
}

async fn start_build_run(
    state: &AppState,
    session: &BuildSession,
    raw_message: &str,
) -> Result<Value> {
    let engine = state.engine()?;
    let skill_names = if engine.skill_manager().snapshot("build-workflow").is_ok() {
        vec!["build-workflow".to_owned()]
    } else {
        Vec::new()
    };
    let prompt = build_session_prompt(session, raw_message);
    let owner = state.operator.principal().id;
    let logical_owner = rushdino_common::digest::sha256_hex(json!([owner, Value::Null]).to_string());
    let request_id = Uuid::new_v4().to_string();
    let admission = crate::run_operations::start(
        state.runtime.as_ref(),
        &logical_owner,
        None,
        &request_id,
        crate::run_operations::StartRunInput {
            message: prompt,
            conversation_id: Some(session.conversation_id.clone()),
            session_id: None,
            profile_id: None,
            model: None,
            thinking_mode: None,
            skill_names,
        },
    )
    .await?;
    let data = match (admission.status, admission.data) {
        (CommandStatus::Accepted | CommandStatus::Succeeded, Some(data)) => data,
        _ => {
            return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "run_admission_unknown",
                message: format!(
                    "Run admission outcome is unknown for request {request_id}."
                ),
            });
        }
    };
    let run = state.runtime.agent_runtime().get_run(&data.run.id).await?;
    Ok(serde_json::to_value(run).unwrap_or(json!({ "id": data.run.id })))
}

async fn load_session_row(state: &AppState, id: &str) -> Result<BuildSession> {
    let row = sqlx::query(
        "SELECT id, title, repo_id, repo_path, base_branch, branch_name, conversation_id, \
         mission_id, mode, status, summary, created_at, updated_at \
         FROM build_sessions WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(state.pool().as_ref())
    .await?
    .ok_or_else(|| AppError::NotFound(format!("unknown build session: {id}")))?;
    let tasks = BotTaskStore::new(state.pool()).list(None, None, None).await?;
    let runs = active_runs_map(state).await;
    map_session(row, &tasks, &runs)
}

pub async fn list_repos(State(state): State<AppState>) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    let rows = sqlx::query(
        "SELECT id, name, path, default_branch, description, created_at, updated_at \
         FROM build_repos ORDER BY updated_at DESC, id ASC",
    )
    .fetch_all(state.pool().as_ref())
    .await?;
    let items: Vec<BuildRepo> = rows.into_iter().map(map_repo).collect();
    Ok(Json(json!({ "items": items })))
}

pub async fn register_repo(
    State(state): State<AppState>,
    Json(payload): Json<RegisterRepoRequest>,
) -> Result<Json<BuildRepo>> {
    require_build_enabled(&state)?;
    let raw_path = payload.path.trim();
    if raw_path.is_empty() {
        return Err(AppError::Validation("repository path is required".into()));
    }
    let canonical = PathBuf::from(raw_path).canonicalize().map_err(|err| {
        AppError::Validation(format!("repository path `{raw_path}` is invalid: {err}"))
    })?;
    if !canonical.is_dir() {
        return Err(AppError::Validation(format!(
            "repository path `{raw_path}` must be an existing directory"
        )));
    }
    let path_str = canonical.to_string_lossy().into_owned();
    let default_branch = detect_default_branch(&canonical);
    let name = payload
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            canonical
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "repo".to_owned());
    let now = now_iso();
    let existing = sqlx::query(
        "SELECT id, name, path, default_branch, description, created_at, updated_at \
         FROM build_repos WHERE path = ?1",
    )
    .bind(&path_str)
    .fetch_optional(state.pool().as_ref())
    .await?;
    if let Some(row) = existing {
        let id: String = row.get("id");
        sqlx::query(
            "UPDATE build_repos SET name = ?1, default_branch = ?2, description = ?3, updated_at = ?4 WHERE id = ?5",
        )
        .bind(&name)
        .bind(&default_branch)
        .bind(payload.description.trim())
        .bind(&now)
        .bind(&id)
        .execute(state.pool().as_ref())
        .await?;
        let updated = sqlx::query(
            "SELECT id, name, path, default_branch, description, created_at, updated_at \
             FROM build_repos WHERE id = ?1",
        )
        .bind(&id)
        .fetch_one(state.pool().as_ref())
        .await?;
        return Ok(Json(map_repo(updated)));
    }

    let id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO build_repos (id, name, path, default_branch, description, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )
    .bind(&id)
    .bind(&name)
    .bind(&path_str)
    .bind(&default_branch)
    .bind(payload.description.trim())
    .bind(&now)
    .bind(&now)
    .execute(state.pool().as_ref())
    .await?;
    let row = sqlx::query(
        "SELECT id, name, path, default_branch, description, created_at, updated_at \
         FROM build_repos WHERE id = ?1",
    )
    .bind(&id)
    .fetch_one(state.pool().as_ref())
    .await?;
    Ok(Json(map_repo(row)))
}

pub async fn delete_repo(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    let res = sqlx::query("DELETE FROM build_repos WHERE id = ?1")
        .bind(&id)
        .execute(state.pool().as_ref())
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("unknown build repo: {id}")));
    }
    Ok(Json(json!({ "deleted": true, "id": id })))
}

pub async fn list_sessions(
    State(state): State<AppState>,
    Query(query): Query<ListSessionsQuery>,
) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    let status_filter = query
        .status
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(BuildSessionStatus::parse)
        .transpose()?;
    let rows = sqlx::query(
        "SELECT id, title, repo_id, repo_path, base_branch, branch_name, conversation_id, \
         mission_id, mode, status, summary, created_at, updated_at \
         FROM build_sessions \
         WHERE (?1 IS NULL OR status = ?1) AND (?2 IS NULL OR repo_id = ?2) \
         ORDER BY updated_at DESC, id ASC",
    )
    .bind(status_filter.map(|s| s.as_str()))
    .bind(query.repo_id.as_deref().filter(|s| !s.trim().is_empty()))
    .fetch_all(state.pool().as_ref())
    .await?;
    let tasks = BotTaskStore::new(state.pool()).list(None, None, None).await?;
    let runs = active_runs_map(&state).await;
    let items: Vec<BuildSession> = rows
        .into_iter()
        .map(|row| map_session(row, &tasks, &runs))
        .collect::<Result<Vec<_>>>()?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_session(
    State(state): State<AppState>,
    Json(payload): Json<CreateSessionRequest>,
) -> Result<Json<BuildSession>> {
    require_build_enabled(&state)?;
    let title = payload.title.trim();
    if title.is_empty() {
        return Err(AppError::Validation("build session title is required".into()));
    }
    let mode = match payload.mode.as_deref() {
        Some(raw) => BuildSessionMode::parse(raw)?,
        None => BuildSessionMode::AutoRun,
    };

    let (repo_id, repo_path) = if let Some(rid) = payload
        .repo_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let row = sqlx::query("SELECT id, path FROM build_repos WHERE id = ?1")
            .bind(rid)
            .fetch_optional(state.pool().as_ref())
            .await?
            .ok_or_else(|| AppError::NotFound(format!("unknown build repo: {rid}")))?;
        (Some(row.get::<String, _>("id")), row.get::<String, _>("path"))
    } else if let Some(path) = payload
        .repo_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let canonical = PathBuf::from(path).canonicalize().map_err(|err| {
            AppError::Validation(format!("repository path `{path}` is invalid: {err}"))
        })?;
        if !canonical.is_dir() {
            return Err(AppError::Validation(format!(
                "repository path `{path}` must be an existing directory"
            )));
        }
        (None, canonical.to_string_lossy().into_owned())
    } else {
        (None, state.config().data_dir.to_string_lossy().into_owned())
    };

    let id = Uuid::new_v4().to_string();
    let (base_branch, branch_name) = prepare_session_branch(&repo_path, title, &id);
    let conversation = ConversationManager::new(state.pool())
        .create_owned_conversation(
            LOCAL_CONVERSATION_OWNER_ID,
            "session",
            &format!("Build: {title}"),
        )
        .await?;
    let mission_id = format!("build-{}", &id[..8]);
    let has_initial = payload
        .initial_message
        .as_deref()
        .is_some_and(|m| !m.trim().is_empty());
    let initial_status = if has_initial && state.engine_opt().is_some() {
        BuildSessionStatus::Analyzing
    } else {
        BuildSessionStatus::Intake
    };
    let now = now_iso();
    sqlx::query(
        "INSERT INTO build_sessions (id, title, repo_id, repo_path, base_branch, branch_name, \
         conversation_id, mission_id, mode, status, summary, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, '', ?11, ?12)",
    )
    .bind(&id)
    .bind(title)
    .bind(&repo_id)
    .bind(&repo_path)
    .bind(&base_branch)
    .bind(&branch_name)
    .bind(&conversation.id)
    .bind(&mission_id)
    .bind(mode.as_str())
    .bind(initial_status.as_str())
    .bind(&now)
    .bind(&now)
    .execute(state.pool().as_ref())
    .await?;

    let mut session = load_session_row(&state, &id).await?;
    if let Some(msg) = payload
        .initial_message
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if state.engine_opt().is_some() {
            start_build_run(&state, &session, msg).await?;
            session = load_session_row(&state, &id).await?;
        }
    }
    Ok(Json(session))
}

pub async fn get_session(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    let session = load_session_row(&state, &id).await?;
    let tag = format!("build:{}", session.id);
    let tasks: Vec<BotTask> = BotTaskStore::new(state.pool())
        .list(None, None, None)
        .await?
        .into_iter()
        .filter(|task| task.labels.iter().any(|l| l == &tag))
        .collect();
    let team_messages: Vec<AgentMessage> = AgentMessageStore::new(state.pool())
        .list_for_chat_or_mission(&session.conversation_id, &session.mission_id, 100)
        .await?;
    Ok(Json(json!({
        "session": session,
        "tasks": tasks,
        "teamMessages": team_messages,
    })))
}

pub async fn update_session(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<UpdateSessionRequest>,
) -> Result<Json<BuildSession>> {
    require_build_enabled(&state)?;
    let current = load_session_row(&state, &id).await?;
    let next_title = payload
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&current.title)
        .to_owned();
    let next_mode = match payload.mode.as_deref() {
        Some(raw) => BuildSessionMode::parse(raw)?,
        None => current.mode,
    };
    let next_status = match payload.status.as_deref() {
        Some(raw) => BuildSessionStatus::parse(raw)?,
        None => current.status,
    };
    let next_summary = payload
        .summary
        .as_deref()
        .map(str::trim)
        .unwrap_or(&current.summary)
        .to_owned();
    let now = now_iso();
    sqlx::query(
        "UPDATE build_sessions SET title = ?1, mode = ?2, status = ?3, summary = ?4, updated_at = ?5 WHERE id = ?6",
    )
    .bind(&next_title)
    .bind(next_mode.as_str())
    .bind(next_status.as_str())
    .bind(&next_summary)
    .bind(&now)
    .bind(&id)
    .execute(state.pool().as_ref())
    .await?;
    Ok(Json(load_session_row(&state, &id).await?))
}

pub async fn send_session_message(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
    Json(payload): Json<SendSessionMessageRequest>,
) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    let msg = payload.message.trim();
    if msg.is_empty() {
        return Err(AppError::Validation("message is required".into()));
    }
    let mut session = load_session_row(&state, &id).await?;
    if let Some(mode_raw) = payload.mode.as_deref() {
        let mode = BuildSessionMode::parse(mode_raw)?;
        let now = now_iso();
        sqlx::query("UPDATE build_sessions SET mode = ?1, updated_at = ?2 WHERE id = ?3")
            .bind(mode.as_str())
            .bind(&now)
            .bind(&id)
            .execute(state.pool().as_ref())
            .await?;
        session.mode = mode;
    }

    if let Some(steering) = payload.steering {
        let snapshot = state
            .engine()?
            .steer_run(&steering.run_id, &steering.request_id, msg)
            .await?;
        let now = now_iso();
        sqlx::query("UPDATE build_sessions SET updated_at = ?1 WHERE id = ?2")
            .bind(&now)
            .bind(&id)
            .execute(state.pool().as_ref())
            .await?;
        let refreshed = load_session_row(&state, &id).await?;
        return Ok(Json(json!({ "session": refreshed, "run": snapshot })));
    }

    let run = start_build_run(&state, &session, msg).await?;
    let next_status = if matches!(
        session.status,
        BuildSessionStatus::Intake | BuildSessionStatus::Done | BuildSessionStatus::WaitingUser
    ) {
        BuildSessionStatus::Analyzing
    } else {
        session.status
    };
    let now = now_iso();
    sqlx::query("UPDATE build_sessions SET status = ?1, updated_at = ?2 WHERE id = ?3")
        .bind(next_status.as_str())
        .bind(&now)
        .bind(&id)
        .execute(state.pool().as_ref())
        .await?;
    let refreshed = load_session_row(&state, &id).await?;
    Ok(Json(json!({ "session": refreshed, "run": run })))
}

pub async fn delete_session(
    AxumPath(id): AxumPath<String>,
    State(state): State<AppState>,
) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    let res = sqlx::query("DELETE FROM build_sessions WHERE id = ?1")
        .bind(&id)
        .execute(state.pool().as_ref())
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("unknown build session: {id}")));
    }
    Ok(Json(json!({ "deleted": true, "id": id })))
}

pub async fn bootstrap_team(State(state): State<AppState>) -> Result<Json<Value>> {
    require_build_enabled(&state)?;
    let presets = [
        PersistTeammateInput {
            name: "build-architect".into(),
            display_name: Some("Architect".into()),
            description: Some(
                "Analyzes codebase impact, designs module boundaries, and splits multi-file work cleanly."
                    .into(),
            ),
            system_prompt: "You are Architect, a senior systems planner. Inspect code read-only, map exact file boundaries, surface risks, and propose clean non-overlapping sub-tasks with verifiable proof criteria."
                .into(),
            rules: Some("Keep analysis concise, grounded in actual file paths, and avoid overlapping file ownership between bots.".into()),
            icon: Some("🧱".into()),
            tools: Some("read, glob, grep, bash".into()),
            skills: Some("build-workflow".into()),
            color: None,
            avatar: None,
            inbox_enabled: Some(true),
            data_capable: false,
            claim_tags: Some("architecture,planning,design".into()),
            temperament: Some("analytical".into()),
            profile_id: None,
            model: None,
            model_tier: Some("balanced".into()),
            effort: None,
            owns: Some("Impact analysis, file-scope partitioning, and technical specifications.".into()),
            anti_jobs: Some("Do not edit production files during read-only triage; do not assign overlapping files.".into()),
            oversight: Some("hand_over".into()),
            proof_requirements: Some("Cited file paths, dependency order, and verification criteria.".into()),
            create: false,
        },
        PersistTeammateInput {
            name: "build-engineer".into(),
            display_name: Some("Builder".into()),
            description: Some(
                "Implements scoped changes, writes focused unit/integration tests, and runs local lint/build checks."
                    .into(),
            ),
            system_prompt: "You are Builder, a pragmatic software engineer. Implement only the files and acceptance criteria assigned to your task, keep code minimal and clean, and run targeted tests before reporting completion."
                .into(),
            rules: Some("Stay strictly within assigned file boundaries and run lint/tests after your final edit.".into()),
            icon: Some("🛠️".into()),
            tools: Some("read, write, edit, glob, grep, bash".into()),
            skills: Some("build-workflow".into()),
            color: None,
            avatar: None,
            inbox_enabled: Some(true),
            data_capable: false,
            claim_tags: Some("implementation,coding,testing".into()),
            temperament: Some("pragmatic".into()),
            profile_id: None,
            model: None,
            model_tier: Some("fast".into()),
            effort: None,
            owns: Some("Scoped code implementation, unit tests, and local build verification.".into()),
            anti_jobs: Some("Do not edit files outside your task scope or skip post-edit checks.".into()),
            oversight: Some("review".into()),
            proof_requirements: Some("Modified file paths and exact test/lint command pass output.".into()),
            create: false,
        },
        PersistTeammateInput {
            name: "build-reviewer".into(),
            display_name: Some("Reviewer".into()),
            description: Some(
                "Reviews full diffs for bugs, contract drift, security regressions, and global check results."
                    .into(),
            ),
            system_prompt: "You are Reviewer, an exacting code and security auditor. Inspect diffs, check documentation and contracts, run verification commands, and either approve with proof or send exact actionable defects back to the author."
                .into(),
            rules: Some("Verify every claim against actual files and fresh command outputs; never hand-wave failures.".into()),
            icon: Some("🔍".into()),
            tools: Some("read, glob, grep, bash".into()),
            skills: Some("build-workflow".into()),
            color: None,
            avatar: None,
            inbox_enabled: Some(true),
            data_capable: false,
            claim_tags: Some("review,security,verification".into()),
            temperament: Some("thorough".into()),
            profile_id: None,
            model: None,
            model_tier: Some("balanced".into()),
            effort: None,
            owns: Some("Diff review, security/regression verification, and release readiness sign-off.".into()),
            anti_jobs: Some("Do not approve without verified check output; do not silently rewrite another bot's branch without noting it.".into()),
            oversight: Some("hand_over".into()),
            proof_requirements: Some("Verified diff review findings and passing check outputs.".into()),
            create: false,
        },
    ];

    let mut created = Vec::new();
    let mut existing = Vec::new();
    let engine = state.engine_opt();
    let offline = if engine.is_none() {
        Some(offline_agent_manager(&state).await?)
    } else {
        None
    };

    for preset in presets {
        let already = match engine.as_ref() {
            Some(eng) => eng.agent_manager().get(&preset.name).is_some(),
            None => offline
                .as_ref()
                .expect("offline manager")
                .get(&preset.name)
                .is_some(),
        };
        if already {
            existing.push(preset.name);
            continue;
        }
        let id = preset.name.clone();
        match engine.as_ref() {
            Some(eng) => {
                eng.persist_teammate(preset).await?;
            }
            None => {
                persist_teammate_async(offline.as_ref().expect("offline manager"), preset).await?;
            }
        }
        created.push(id);
    }

    Ok(Json(json!({
        "created": created,
        "existing": existing,
    })))
}
