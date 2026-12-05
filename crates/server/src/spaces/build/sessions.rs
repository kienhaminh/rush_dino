use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::Row;

use rushdino_agent::{
    conversation::ConversationManager, AgentMessage, AgentMessageStore, BotTask, BotTaskPriority,
    BotTaskStatus, RunListFilter,
};
use rushdino_common::{
    error::RefusalKind, models::LOCAL_CONVERSATION_OWNER_ID, AppError, Result,
};
use uuid::Uuid;

use super::{
    detect_default_branch, git_status, measure, now_iso, project_files,
    repos::{find_repo_id_by_path, load_repo_by_id, load_repos_with_meta},
    worktrees,
};
use crate::{
    run_operations::SteeringInput,
    runtime_state::RuntimeState,
    spaces::{
        is_active_run, project_source,
        shared::{
            mission_lifecycle::retire_mission,
            turns::{require_turn_message, submit_or_steer_turn, SpaceTurnInput},
        },
        slugify,
    },
};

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
    pub fn as_str(self) -> &'static str {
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

    pub fn parse(raw: &str) -> Result<Self> {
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    pub repo_path: String,
    pub base_branch: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch_name: Option<String>,
    /// The session's own git worktree inside its project; absent for a session working in place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<String>,
    pub conversation_id: String,
    pub mission_id: String,
    pub status: BuildSessionStatus,
    pub summary: String,
    pub task_counts: BuildTaskCounts,
    /// When the operator pinned it to the sidebar; absent when not pinned.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pinned_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_run_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_run_state: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSessionRequest {
    pub title: Option<String>,
    pub status: Option<String>,
    pub summary: Option<String>,
}

fn tally_task_status(counts: &mut BuildTaskCounts, status: BotTaskStatus) {
    counts.total += 1;
    match status {
        BotTaskStatus::Backlog => counts.backlog += 1,
        BotTaskStatus::InProgress => counts.in_progress += 1,
        BotTaskStatus::Review => counts.review += 1,
        BotTaskStatus::Blocked => counts.blocked += 1,
        BotTaskStatus::Done => counts.done += 1,
    }
}

fn map_session(
    row: sqlx::sqlite::SqliteRow,
    task_counts: BuildTaskCounts,
    active_run: Option<(String, String)>,
) -> Result<BuildSession> {
    let status_raw: String = row.try_get("status")?;
    Ok(BuildSession {
        task_counts,
        active_run_id: active_run.as_ref().map(|(rid, _)| rid.clone()),
        active_run_state: active_run.map(|(_, st)| st),
        project_name: row.try_get("project_name")?,
        id: row.try_get("id")?,
        title: row.try_get("title")?,
        repo_id: row.try_get("repo_id")?,
        repo_path: row.try_get("repo_path")?,
        base_branch: row.try_get("base_branch")?,
        branch_name: row.try_get("branch_name")?,
        worktree_path: row.try_get("worktree_path")?,
        pinned_at: row.try_get("pinned_at")?,
        conversation_id: row.try_get("conversation_id")?,
        mission_id: row.try_get("mission_id")?,
        status: BuildSessionStatus::parse(&status_raw)?,
        summary: row.try_get("summary")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

async fn counts_for_session_id(
    pool: &sqlx::SqlitePool,
    session_id: &str,
) -> Result<BuildTaskCounts> {
    let tag = format!("build:{session_id}");
    let statuses: Vec<String> = sqlx::query_scalar(
        "SELECT status FROM bot_tasks \
         WHERE EXISTS (SELECT 1 FROM json_each(labels_json) WHERE value = ?1)",
    )
    .bind(&tag)
    .fetch_all(pool)
    .await?;
    let mut counts = BuildTaskCounts::default();
    for raw in statuses {
        if let Ok(status) = BotTaskStatus::parse(&raw) {
            tally_task_status(&mut counts, status);
        }
    }
    Ok(counts)
}

async fn load_tasks_for_session(pool: &sqlx::SqlitePool, session_id: &str) -> Result<Vec<BotTask>> {
    let tag = format!("build:{session_id}");
    let rows = sqlx::query(
        "SELECT id, title, description, status, priority, assigned_agent, position, \
         last_message_id, expected_proof, labels_json, created_by, created_at, updated_at, \
         completed_at FROM bot_tasks \
         WHERE EXISTS (SELECT 1 FROM json_each(labels_json) WHERE value = ?1) \
         ORDER BY position ASC, updated_at DESC",
    )
    .bind(&tag)
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|row| {
            let status_raw: String = row.try_get("status")?;
            let priority_raw: String = row.try_get("priority")?;
            let labels_json: String = row.try_get("labels_json")?;
            Ok(BotTask {
                id: row.try_get("id")?,
                title: row.try_get("title")?,
                description: row.try_get("description")?,
                status: BotTaskStatus::parse(&status_raw)?,
                priority: BotTaskPriority::parse(&priority_raw)?,
                assigned_agent: row.try_get("assigned_agent")?,
                position: row.try_get("position")?,
                last_message_id: row.try_get("last_message_id")?,
                expected_proof: row.try_get("expected_proof")?,
                labels: serde_json::from_str(&labels_json).unwrap_or_default(),
                created_by: row.try_get("created_by")?,
                created_at: row.try_get("created_at")?,
                updated_at: row.try_get("updated_at")?,
                completed_at: row.try_get("completed_at")?,
                parent_id: None,
                areas: Vec::new(),
            })
        })
        .collect()
}

async fn active_run_for_conversation(
    runtime: &rushdino_agent::AgentRuntime,
    conversation_id: &str,
) -> Option<(String, String)> {
    let runs = runtime
        .list_runs(RunListFilter {
            conversation_id: Some(conversation_id.to_owned()),
            limit: 20,
            ..Default::default()
        })
        .await
        .ok()?;
    runs.into_iter()
        .find(|run| is_active_run(run.state))
        .map(|run| (run.id, format!("{:?}", run.state).to_ascii_lowercase()))
}

pub async fn load_session_by_id(
    pool: &Arc<sqlx::SqlitePool>,
    runtime: &rushdino_agent::AgentRuntime,
    id: &str,
) -> Result<BuildSession> {
    let row = sqlx::query(
        "SELECT s.id, s.title, s.repo_id, r.name AS project_name, s.repo_path, s.base_branch, \
         s.branch_name, s.conversation_id, s.mission_id, s.status, s.summary, s.created_at, \
         s.updated_at, s.worktree_path, s.pinned_at \
         FROM build_sessions s LEFT JOIN build_repos r ON r.id = s.repo_id \
         WHERE s.id = ?1",
    )
    .bind(id)
    .fetch_optional(pool.as_ref())
    .await?
    .ok_or_else(|| AppError::NotFound(format!("unknown build session: {id}")))?;
    let conversation_id: String = row.try_get("conversation_id")?;
    let counts = counts_for_session_id(pool.as_ref(), id).await?;
    let active_run = active_run_for_conversation(runtime, &conversation_id).await;
    map_session(row, counts, active_run)
}

pub async fn list_sessions_rows(
    pool: &Arc<sqlx::SqlitePool>,
    runtime: &rushdino_agent::AgentRuntime,
    status_raw: Option<&str>,
    repo_id: Option<&str>,
) -> Result<Vec<BuildSession>> {
    let status_filter = status_raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(BuildSessionStatus::parse)
        .transpose()?;
    let rows = sqlx::query(
        "SELECT s.id, s.title, s.repo_id, r.name AS project_name, s.repo_path, s.base_branch, \
         s.branch_name, s.conversation_id, s.mission_id, s.status, s.summary, s.created_at, \
         s.updated_at, s.worktree_path, s.pinned_at \
         FROM build_sessions s LEFT JOIN build_repos r ON r.id = s.repo_id \
         WHERE (?1 IS NULL OR s.status = ?1) AND (?2 IS NULL OR s.repo_id = ?2) \
         ORDER BY s.updated_at DESC, s.id ASC",
    )
    .bind(status_filter.map(|s| s.as_str()))
    .bind(repo_id.filter(|s| !s.trim().is_empty()))
    .fetch_all(pool.as_ref())
    .await?;

    let mut counts_by_session: HashMap<String, BuildTaskCounts> = HashMap::new();
    let task_rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT status, labels_json FROM bot_tasks WHERE labels_json LIKE '%\"build:%'",
    )
    .fetch_all(pool.as_ref())
    .await?;
    for (status_raw, labels_json) in task_rows {
        let Ok(status) = BotTaskStatus::parse(&status_raw) else {
            continue;
        };
        let Ok(labels) = serde_json::from_str::<Vec<String>>(&labels_json) else {
            continue;
        };
        for label in labels {
            if let Some(session_id) = label.strip_prefix("build:") {
                let entry = counts_by_session.entry(session_id.to_owned()).or_default();
                tally_task_status(entry, status);
            }
        }
    }

    let runs = crate::spaces::active_runs_map_from(runtime).await;
    rows.into_iter()
        .map(|row| {
            let id: String = row.try_get("id")?;
            let conversation_id: String = row.try_get("conversation_id")?;
            let counts = counts_by_session.remove(&id).unwrap_or_default();
            let active_run = runs.get(&conversation_id).cloned();
            map_session(row, counts, active_run)
        })
        .collect::<Result<Vec<_>>>()
}

pub async fn get_session_detail(
    pool: &Arc<sqlx::SqlitePool>,
    runtime: &rushdino_agent::AgentRuntime,
    id: &str,
) -> Result<Value> {
    let session = load_session_by_id(pool, runtime, id).await?;
    let project = match session.repo_id.as_deref() {
        Some(rid) => load_repos_with_meta(pool.as_ref(), Some(rid))
            .await?
            .into_iter()
            .next(),
        None => None,
    };
    let tasks = load_tasks_for_session(pool.as_ref(), &session.id).await?;
    let team_messages: Vec<AgentMessage> = AgentMessageStore::new(pool.clone())
        .list_for_chat_or_mission(&session.conversation_id, &session.mission_id, 100)
        .await?;
    Ok(json!({
        "session": session,
        "project": project,
        "tasks": tasks,
        "teamMessages": team_messages,
    }))
}

pub async fn update_session_row(
    pool: &Arc<sqlx::SqlitePool>,
    runtime: &rushdino_agent::AgentRuntime,
    id: &str,
    payload: UpdateSessionRequest,
) -> Result<BuildSession> {
    let current = load_session_by_id(pool, runtime, id).await?;
    let next_title = payload
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&current.title)
        .to_owned();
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
        "UPDATE build_sessions SET title = ?1, status = ?2, summary = ?3, updated_at = ?4 WHERE id = ?5",
    )
    .bind(&next_title)
    .bind(next_status.as_str())
    .bind(&next_summary)
    .bind(&now)
    .bind(id)
    .execute(pool.as_ref())
    .await?;
    load_session_by_id(pool, runtime, id).await
}

/// The session's recorded worktree, checked against its project; `None` when it has none or the
/// project or folder is gone (nothing left to clean up).
pub(crate) async fn session_worktree_in(
    pool: &sqlx::SqlitePool,
    session_id: &str,
) -> Result<
    Option<(
        std::path::PathBuf,
        worktrees::SessionWorktree,
        Option<String>,
    )>,
> {
    let row: Option<(Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT s.worktree_path, r.path, s.branch_name FROM build_sessions s \
         LEFT JOIN build_repos r ON r.id = s.repo_id WHERE s.id = ?1",
    )
    .bind(session_id)
    .fetch_optional(pool)
    .await?;
    let Some((Some(recorded), Some(project), branch)) = row else {
        return Ok(None);
    };
    let Ok(project) = Path::new(&project).canonicalize() else {
        return Ok(None);
    };
    // A turn that may write, or once could write, the project's own `.git` could have set up git
    // config that runs a command when the server syncs or compares; until the operator reviews the
    // project, the server leaves such a working copy alone.
    if rushdino_agent::mission_folders::untrusted(pool, &project)
        .await?
        .is_some()
    {
        return Ok(None);
    }
    match worktrees::locate(&project, Path::new(&recorded)) {
        Ok(worktree) => Ok(Some((project, worktree, branch))),
        Err(_) => Ok(None),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn insert_session_row(
    pool: &sqlx::SqlitePool,
    id: &str,
    title: &str,
    repo_id: &str,
    repo_path: &str,
    base_branch: &str,
    branch_name: Option<&str>,
    conversation_id: &str,
    mission_id: &str,
    initial_status: BuildSessionStatus,
    worktree_path: Option<&str>,
) -> Result<()> {
    let now = now_iso();
    sqlx::query(
        "INSERT INTO build_sessions (id, title, repo_id, repo_path, base_branch, branch_name, \
         conversation_id, mission_id, status, summary, created_at, updated_at, worktree_path) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, '', ?10, ?10, ?11)",
    )
    .bind(id)
    .bind(title)
    .bind(repo_id)
    .bind(repo_path)
    .bind(base_branch)
    .bind(branch_name)
    .bind(conversation_id)
    .bind(mission_id)
    .bind(initial_status.as_str())
    .bind(&now)
    .bind(worktree_path)
    .execute(pool)
    .await?;
    Ok(())
}

pub(crate) async fn touch_session_row(pool: &sqlx::SqlitePool, id: &str) -> Result<()> {
    sqlx::query("UPDATE build_sessions SET updated_at = ?1 WHERE id = ?2")
        .bind(now_iso())
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub(crate) async fn advance_session_status_row(
    pool: &sqlx::SqlitePool,
    id: &str,
    status: BuildSessionStatus,
) -> Result<()> {
    sqlx::query("UPDATE build_sessions SET status = ?1, updated_at = ?2 WHERE id = ?3")
        .bind(status.as_str())
        .bind(now_iso())
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub(crate) async fn session_mission_id(
    pool: &sqlx::SqlitePool,
    id: &str,
) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT mission_id FROM build_sessions WHERE id = ?1")
            .bind(id)
            .fetch_optional(pool)
            .await?,
    )
}

pub(crate) async fn delete_session_row(pool: &sqlx::SqlitePool, id: &str) -> Result<()> {
    sqlx::query("DELETE FROM build_sessions WHERE id = ?1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Syncs a session's branch back into its project best-effort, removes its worktree (refusing with
/// `worktree_has_changes` unless `force` is true), retires its mission, and deletes the session.
pub async fn delete_session_and_worktree(
    pool: &sqlx::SqlitePool,
    background_processes: &rushdino_agent::background_processes::BackgroundProcesses,
    id: &str,
    force: bool,
) -> Result<()> {
    let Some(mission) = session_mission_id(pool, id).await? else {
        return Err(AppError::NotFound(format!("unknown build session: {id}")));
    };
    let worktree = session_worktree_in(pool, id).await?;
    if let (Some((project, worktree, branch)), false) = (worktree.as_ref(), force) {
        let (project, worktree, branch) = (
            project.clone(),
            worktree.clone(),
            branch.clone().unwrap_or_default(),
        );
        let dirty = tokio::task::spawn_blocking(move || {
            worktrees::has_uncommitted_changes(&project, &worktree, &branch)
        })
        .await
        .map_err(|error| AppError::Agent(format!("worktree check failed: {error}")))??;
        if dirty {
            return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "worktree_has_changes",
                message: "this session's worktree has uncommitted changes; commit them or delete with force".into(),
            });
        }
    }
    retire_mission(pool, background_processes, &mission).await?;
    if let Some((project, worktree, branch)) = worktree {
        tokio::task::spawn_blocking(move || {
            // Best effort: the branch reaches the project before its working copy goes.
            if let Some(branch) = branch.as_deref() {
                let _ = worktrees::sync_branch(&project, &worktree, branch);
            }
            worktrees::remove(&worktree)
        })
        .await
        .map_err(|error| AppError::Agent(format!("worktree removal failed: {error}")))??;
    }
    delete_session_row(pool, id).await?;
    Ok(())
}

/// Brings a worktree session's branch into the project best-effort.
pub(crate) async fn sync_session_branch(pool: &sqlx::SqlitePool, id: &str) -> Result<()> {
    if let Some((project, worktree, Some(branch))) = session_worktree_in(pool, id).await? {
        let _ = tokio::task::spawn_blocking(move || {
            worktrees::sync_branch(&project, &worktree, &branch)
        })
        .await;
    }
    Ok(())
}

/// Syncs the session's branch best-effort and reads changed files and PR/check/review status.
pub async fn read_session_git_status(
    pool: &Arc<sqlx::SqlitePool>,
    runtime: &rushdino_agent::AgentRuntime,
    id: &str,
) -> Result<git_status::GitStatus> {
    let session = load_session_by_id(pool, runtime, id).await?;
    sync_session_branch(pool.as_ref(), &session.id).await?;
    Ok(git_status::read(
        Path::new(&session.repo_path),
        &session.base_branch,
        session.branch_name.as_deref(),
    )
    .await)
}

/// The folder the inspector and side panel read for a session: the project checkout (`repo_path`).
/// Per `docs/features/spaces.md`, the server never inspects `.git` or files inside a bot-writable
/// session worktree directly.
pub(crate) fn session_folder(session: &BuildSession) -> &Path {
    Path::new(&session.repo_path)
}

pub(crate) async fn read_session_tree(
    pool: &Arc<sqlx::SqlitePool>,
    runtime: &rushdino_agent::AgentRuntime,
    id: &str,
) -> Result<project_files::FileTree> {
    let session = load_session_by_id(pool, runtime, id).await?;
    project_files::list_files(session_folder(&session)).await
}

pub(crate) async fn read_session_file(
    pool: &Arc<sqlx::SqlitePool>,
    runtime: &rushdino_agent::AgentRuntime,
    id: &str,
    path: &str,
) -> Result<project_files::FileContent> {
    let session = load_session_by_id(pool, runtime, id).await?;
    project_files::read_file(session_folder(&session), path).await
}

pub(crate) async fn list_session_processes(
    pool: &Arc<sqlx::SqlitePool>,
    runtime: &rushdino_agent::AgentRuntime,
    background_processes: &rushdino_agent::background_processes::BackgroundProcesses,
    id: &str,
) -> Result<Value> {
    let session = load_session_by_id(pool, runtime, id).await?;
    let items = background_processes.list_mission(&session.mission_id);
    Ok(json!({ "items": items }))
}

pub(crate) async fn read_session_diff(
    pool: &Arc<sqlx::SqlitePool>,
    runtime: &rushdino_agent::AgentRuntime,
    id: &str,
    path: &str,
) -> Result<project_files::FileDiff> {
    let session = load_session_by_id(pool, runtime, id).await?;
    let branch = session
        .branch_name
        .as_deref()
        .ok_or_else(|| AppError::Validation("this session has no branch to compare".into()))?;
    sync_session_branch(pool.as_ref(), &session.id).await?;
    project_files::file_diff(session_folder(&session), &session.base_branch, branch, path).await
}

pub async fn measure_session_disk(
    pool: &Arc<sqlx::SqlitePool>,
    runtime: &rushdino_agent::AgentRuntime,
    id: &str,
) -> Result<Value> {
    load_session_by_id(pool, runtime, id).await?;
    let worktree = session_worktree_in(pool.as_ref(), id)
        .await?
        .map(|(_, wt, _)| wt.path);
    let bytes = match worktree.clone() {
        Some(path) => measure(vec![path]).await?,
        None => 0,
    };
    Ok(json!({
        "sessionId": id,
        "worktreePath": worktree.map(|path| path.to_string_lossy().into_owned()),
        "bytes": bytes,
    }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSessionRequest {
    pub title: String,
    pub repo_id: Option<String>,
    pub repo_path: Option<String>,
    pub initial_message: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendSessionMessageRequest {
    pub message: String,
    pub steering: Option<SteeringInput>,
}

/// Starts the session's own worktree on a new `build/<slug>-<id>` branch when the project is a
/// repository's top level with its own `.git`; any other folder works in place with no branch.
/// Returns `(base_branch, branch_name, worktree_path)`.
async fn prepare_session_worktree(
    repo_path: &str,
    title: &str,
    session_id: &str,
) -> Result<(String, Option<String>, Option<String>)> {
    let project = Path::new(repo_path).to_path_buf();
    let short_id = session_id[..session_id.len().min(6)].to_owned();
    let name = format!("{}-{short_id}", slugify(title, "session"));
    let branch = format!("build/{name}");
    tokio::task::spawn_blocking(move || {
        let Some(worktree) = worktrees::create(&project, &name, &branch)? else {
            return Ok(("main".to_owned(), None, None));
        };
        Ok((
            detect_default_branch(&project),
            Some(branch),
            Some(worktree.path.to_string_lossy().into_owned()),
        ))
    })
    .await
    .map_err(|error| AppError::Agent(format!("worktree setup failed: {error}")))?
}

fn build_session_prompt(session: &BuildSession, user_message: &str) -> String {
    let project = session
        .project_name
        .as_deref()
        .unwrap_or("Workspace default");
    let repo = session
        .worktree_path
        .as_deref()
        .or(Some(session.repo_path.as_str()))
        .filter(|path| !path.trim().is_empty())
        .unwrap_or("(workspace default)");
    let branch = session
        .branch_name
        .as_deref()
        .unwrap_or(&session.base_branch);
    format!(
        "[Build Session: {id} | Project: {project} | Repo: {repo} | Branch: {branch} | Mission: {mission} | Board label: build:{id}]\n\n{user_message}",
        id = session.id,
        mission = session.mission_id,
    )
}

async fn start_build_run(
    runtime: &RuntimeState,
    operator_id: &str,
    session: &BuildSession,
    raw_message: &str,
) -> Result<Value> {
    // Every turn on this mission works in, and writes only to, the project folder; re-checked
    // here so a project removed or moved since the session started never runs unfenced.
    let repo_id = session.repo_id.as_deref().ok_or_else(|| {
        AppError::Validation("this session has no project; start a new session in a project".into())
    })?;
    let repo = load_repo_by_id(runtime.pool().as_ref(), repo_id).await?;
    let folder = project_source::validate_folder(
        &repo.path,
        &runtime.config().data_dir,
        dirs::home_dir().as_deref(),
    )?;
    // A session with its own working copy is pinned to it; the project's `.git` is never part of
    // what its bots may write.
    let workspace = match session.worktree_path.as_deref() {
        Some(recorded) => worktrees::locate(&folder, Path::new(recorded))?.path,
        None => folder,
    };
    let outcome = submit_or_steer_turn(
        runtime,
        operator_id,
        SpaceTurnInput {
            message: raw_message.to_owned(),
            prompt: build_session_prompt(session, raw_message),
            conversation_id: session.conversation_id.clone(),
            mission_id: Some(session.mission_id.clone()),
            skill_name: "build-workflow",
            fenced_folder: Some(workspace),
            memory_project_id: Some(repo_id.to_owned()),
            steering: None,
        },
    )
    .await?;
    Ok(outcome.run)
}

pub(crate) async fn create_build_session(
    runtime: &RuntimeState,
    operator_id: &str,
    payload: CreateSessionRequest,
) -> Result<BuildSession> {
    let title = payload.title.trim();
    if title.is_empty() {
        return Err(AppError::Validation(
            "build session title is required".into(),
        ));
    }

    let pool = runtime.pool();
    let runtime_home = &runtime.config().data_dir;
    let user_home = dirs::home_dir();
    let (repo_id, repo_path) = if let Some(repo_id) = payload
        .repo_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        let repo = load_repo_by_id(pool.as_ref(), repo_id).await?;
        (
            repo.id,
            project_source::validate_folder(&repo.path, runtime_home, user_home.as_deref())?,
        )
    } else if let Some(path) = payload.repo_path.as_deref() {
        let folder =
            project_source::validate_folder(path.trim(), runtime_home, user_home.as_deref())?;
        let repo_id =
            find_repo_id_by_path(pool.as_ref(), folder.to_string_lossy().as_ref())
                .await?
                .ok_or_else(|| {
                    AppError::Validation(
                        "register the project folder before creating a session".into(),
                    )
                })?;
        (repo_id, folder)
    } else {
        return Err(AppError::Validation(
            "a registered project is required".into(),
        ));
    };
    let repo_path = repo_path.to_string_lossy().into_owned();
    let initial_message = payload
        .initial_message
        .as_deref()
        .map(str::trim)
        .filter(|message| !message.is_empty());
    if initial_message.is_some() {
        runtime.engine()?;
    }

    let id = Uuid::new_v4().to_string();
    // Read from the database first; git (hardened, read-only) runs only to tell whether the
    // refusal applies, since a folder without its own `.git` works in place anyway.
    use rushdino_agent::mission_folders::{untrusted, Untrusted};
    let trust = untrusted(pool.as_ref(), Path::new(&repo_path)).await?;
    if trust.is_some() && worktrees::own_git_dir(Path::new(&repo_path)).is_some() {
        match trust {
            Some(Untrusted::PinnedInPlace) => return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "project_pinned_in_place",
                message: "a session working in this project's folder itself (or a folder above it) can write its .git; delete that session before starting one with its own worktree".into(),
            }),
            Some(Untrusted::NeedsReview) => return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "project_needs_review",
                message: "a removed session worked in this project's folder itself and could have changed its .git; check .git/config, .git/hooks and .git/info/attributes, then confirm the review".into(),
            }),
            None => {}
        }
    }
    let (base_branch, branch_name, worktree_path) =
        prepare_session_worktree(&repo_path, title, &id).await?;
    let conversation = ConversationManager::new(pool.clone())
        .create_owned_conversation(
            LOCAL_CONVERSATION_OWNER_ID,
            "session",
            &format!("Build: {title}"),
        )
        .await?;
    let mission_id = format!("build-{id}");
    let initial_status = if initial_message.is_some() {
        BuildSessionStatus::Analyzing
    } else {
        BuildSessionStatus::Intake
    };
    insert_session_row(
        pool.as_ref(),
        &id,
        title,
        &repo_id,
        &repo_path,
        &base_branch,
        branch_name.as_deref(),
        &conversation.id,
        &mission_id,
        initial_status,
        worktree_path.as_deref(),
    )
    .await?;

    let agent_runtime = runtime.agent_runtime();
    let session = load_session_by_id(&pool, agent_runtime.as_ref(), &id).await?;
    if let Some(message) = initial_message {
        start_build_run(runtime, operator_id, &session, message).await?;
        return load_session_by_id(&pool, agent_runtime.as_ref(), &id).await;
    }
    Ok(session)
}

pub(crate) async fn send_build_session_message(
    runtime: &RuntimeState,
    operator_id: &str,
    id: &str,
    payload: SendSessionMessageRequest,
) -> Result<Value> {
    let msg = require_turn_message(&payload.message)?;
    let pool = runtime.pool();
    let agent_runtime = runtime.agent_runtime();
    let session = load_session_by_id(&pool, agent_runtime.as_ref(), id).await?;
    if let Some(steering) = payload.steering {
        let outcome = submit_or_steer_turn(
            runtime,
            operator_id,
            SpaceTurnInput {
                message: msg.to_owned(),
                prompt: String::new(),
                conversation_id: session.conversation_id.clone(),
                mission_id: Some(session.mission_id.clone()),
                skill_name: "build-workflow",
                fenced_folder: None,
                memory_project_id: None,
                steering: Some(steering),
            },
        )
        .await?;
        touch_session_row(pool.as_ref(), id).await?;
        let refreshed = load_session_by_id(&pool, agent_runtime.as_ref(), id).await?;
        return Ok(json!({
            "session": refreshed,
            "run": outcome.run,
        }));
    }

    let run = start_build_run(runtime, operator_id, &session, msg).await?;
    let next_status = if matches!(
        session.status,
        BuildSessionStatus::Intake | BuildSessionStatus::Done | BuildSessionStatus::WaitingUser
    ) {
        BuildSessionStatus::Analyzing
    } else {
        session.status
    };
    advance_session_status_row(pool.as_ref(), id, next_status).await?;
    let refreshed = load_session_by_id(&pool, agent_runtime.as_ref(), id).await?;
    Ok(json!({
        "session": refreshed,
        "run": run,
    }))
}
