//! Domain queries, status transitions, and disk measurement for Space Build (`builtin:build`).

pub mod git_status;
pub mod project_files;
pub mod project_source;
pub mod worktrees;

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use rushdino_agent::{AgentMessage, AgentMessageStore, BotTask, BotTaskStore, RunListFilter};
use rushdino_common::{AppError, Result};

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

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildRepo {
    pub id: String,
    pub name: String,
    pub path: String,
    pub default_branch: String,
    pub source_url: Option<String>,
    /// When the operator pinned it to the sidebar; absent when not pinned.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pinned_at: Option<String>,
    pub session_count: usize,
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

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSessionRequest {
    pub title: Option<String>,
    pub status: Option<String>,
    pub summary: Option<String>,
}

pub(crate) fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub async fn load_repos_with_meta(
    pool: &sqlx::SqlitePool,
    repo_id: Option<&str>,
) -> Result<Vec<BuildRepo>> {
    let rows = sqlx::query(
        "SELECT id, name, path, default_branch, source_url, pinned_at, created_at, updated_at, \
         (SELECT COUNT(*) FROM build_sessions WHERE repo_id = build_repos.id) AS session_count \
         FROM build_repos WHERE (?1 IS NULL OR id = ?1) ORDER BY updated_at DESC, id ASC",
    )
    .bind(repo_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| BuildRepo {
            id: row.get("id"),
            name: row.get("name"),
            path: row.get("path"),
            default_branch: row.get("default_branch"),
            source_url: row.get("source_url"),
            pinned_at: row.get("pinned_at"),
            session_count: row.get::<i64, _>("session_count") as usize,
            created_at: row.get("created_at"),
            updated_at: row.get("updated_at"),
        })
        .collect())
}

pub(crate) async fn load_repo_by_id(pool: &sqlx::SqlitePool, id: &str) -> Result<BuildRepo> {
    load_repos_with_meta(pool, Some(id))
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| AppError::NotFound(format!("unknown build repo: {id}")))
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
    project_names: &HashMap<String, String>,
) -> Result<BuildSession> {
    let id: String = row.get("id");
    let conversation_id: String = row.get("conversation_id");
    let repo_id: Option<String> = row.get("repo_id");
    let status_raw: String = row.get("status");
    let active = runs_by_conv.get(&conversation_id);
    Ok(BuildSession {
        task_counts: counts_for_session(tasks, &id),
        active_run_id: active.map(|(rid, _)| rid.clone()),
        active_run_state: active.map(|(_, st)| st.clone()),
        project_name: repo_id
            .as_ref()
            .and_then(|rid| project_names.get(rid).cloned()),
        id,
        title: row.get("title"),
        repo_id,
        repo_path: row.get("repo_path"),
        base_branch: row.get("base_branch"),
        branch_name: row.get("branch_name"),
        worktree_path: row.get("worktree_path"),
        pinned_at: row.get("pinned_at"),
        conversation_id,
        mission_id: row.get("mission_id"),
        status: BuildSessionStatus::parse(&status_raw)?,
        summary: row.get("summary"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    })
}

async fn project_name_map(pool: &sqlx::SqlitePool) -> Result<HashMap<String, String>> {
    let rows = sqlx::query("SELECT id, name FROM build_repos")
        .fetch_all(pool)
        .await?;
    Ok(rows
        .into_iter()
        .map(|row| (row.get::<String, _>("id"), row.get::<String, _>("name")))
        .collect())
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

pub async fn load_session_by_id(
    pool: &Arc<sqlx::SqlitePool>,
    runtime: &rushdino_agent::AgentRuntime,
    id: &str,
) -> Result<BuildSession> {
    let row = sqlx::query(
        "SELECT id, title, repo_id, repo_path, base_branch, branch_name, conversation_id, \
         mission_id, status, summary, created_at, updated_at, worktree_path, pinned_at \
         FROM build_sessions WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(pool.as_ref())
    .await?
    .ok_or_else(|| AppError::NotFound(format!("unknown build session: {id}")))?;
    let tasks = BotTaskStore::new(pool.clone())
        .list(None, None, None)
        .await?;
    let runs = active_runs_map_from(runtime).await;
    let names = project_name_map(pool.as_ref()).await?;
    map_session(row, &tasks, &runs, &names)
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
        "SELECT id, title, repo_id, repo_path, base_branch, branch_name, conversation_id, \
         mission_id, status, summary, created_at, updated_at, worktree_path, pinned_at \
         FROM build_sessions \
         WHERE (?1 IS NULL OR status = ?1) AND (?2 IS NULL OR repo_id = ?2) \
         ORDER BY updated_at DESC, id ASC",
    )
    .bind(status_filter.map(|s| s.as_str()))
    .bind(repo_id.filter(|s| !s.trim().is_empty()))
    .fetch_all(pool.as_ref())
    .await?;
    let tasks = BotTaskStore::new(pool.clone())
        .list(None, None, None)
        .await?;
    let runs = active_runs_map_from(runtime).await;
    let names = project_name_map(pool.as_ref()).await?;
    rows.into_iter()
        .map(|row| map_session(row, &tasks, &runs, &names))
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
    let tag = format!("build:{}", session.id);
    let tasks: Vec<BotTask> = BotTaskStore::new(pool.clone())
        .list(None, None, None)
        .await?
        .into_iter()
        .filter(|task| task.labels.iter().any(|l| l == &tag))
        .collect();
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

pub(crate) fn detect_default_branch(repo: &Path) -> String {
    let Ok(output) = worktrees::git(repo)
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .output()
    else {
        return "main".to_owned();
    };
    if !output.status.success() {
        return "main".to_owned();
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if text.is_empty() || text == "HEAD" {
        "main".to_owned()
    } else {
        text
    }
}

pub(crate) async fn register_repo_row(
    pool: &sqlx::SqlitePool,
    name: &str,
    path: &str,
    default_branch: &str,
    source_url: Option<&str>,
) -> Result<BuildRepo> {
    let id: String = sqlx::query_scalar(
        "INSERT INTO build_repos (id, name, path, default_branch, source_url, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6) \
         ON CONFLICT(path) DO UPDATE SET name = excluded.name, \
         default_branch = excluded.default_branch, \
         source_url = COALESCE(excluded.source_url, build_repos.source_url), \
         updated_at = excluded.updated_at RETURNING id",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(name)
    .bind(path)
    .bind(default_branch)
    .bind(source_url)
    .bind(now_iso())
    .fetch_one(pool)
    .await?;
    load_repo_by_id(pool, &id).await
}

pub(crate) async fn update_repo_row(
    pool: &sqlx::SqlitePool,
    id: &str,
    name: &str,
) -> Result<BuildRepo> {
    let result = sqlx::query("UPDATE build_repos SET name = ?1, updated_at = ?2 WHERE id = ?3")
        .bind(name)
        .bind(now_iso())
        .bind(id)
        .execute(pool)
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("unknown build repo: {id}")));
    }
    load_repo_by_id(pool, id).await
}

/// Keeps an existing pin's time, so re-pinning does not reorder the Pinned list.
pub(crate) async fn set_pin_row(
    pool: &sqlx::SqlitePool,
    table: &'static str,
    id: &str,
    pinned: bool,
) -> Result<()> {
    let result = if pinned {
        let sql = format!("UPDATE {table} SET pinned_at = COALESCE(pinned_at, ?1) WHERE id = ?2");
        sqlx::query(&sql)
            .bind(now_iso())
            .bind(id)
            .execute(pool)
            .await?
    } else {
        let sql = format!("UPDATE {table} SET pinned_at = NULL WHERE id = ?1");
        sqlx::query(&sql).bind(id).execute(pool).await?
    };
    if result.rows_affected() == 0 {
        let kind = if table == "build_repos" {
            "repo"
        } else {
            "session"
        };
        return Err(AppError::NotFound(format!("unknown build {kind}: {id}")));
    }
    Ok(())
}

pub(crate) async fn delete_repo_row(
    pool: &sqlx::SqlitePool,
    background_processes: &rushdino_agent::background_processes::BackgroundProcesses,
    id: &str,
) -> Result<()> {
    let missions: Vec<String> =
        sqlx::query_scalar("SELECT mission_id FROM build_sessions WHERE repo_id = ?1")
            .bind(id)
            .fetch_all(pool)
            .await?;
    for mission in missions {
        rushdino_agent::mission_folders::retire_and_stop(pool, background_processes, &mission)
            .await?;
    }
    let res = sqlx::query("DELETE FROM build_repos WHERE id = ?1")
        .bind(id)
        .execute(pool)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("unknown build repo: {id}")));
    }
    Ok(())
}

pub(crate) async fn find_repo_id_by_path(
    pool: &sqlx::SqlitePool,
    path: &str,
) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT id FROM build_repos WHERE path = ?1")
            .bind(path)
            .fetch_optional(pool)
            .await?,
    )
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

pub async fn measure_repo_disk(pool: &sqlx::SqlitePool, id: &str) -> Result<Value> {
    load_repo_by_id(pool, id).await?;
    let sessions: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM build_sessions WHERE repo_id = ?1 AND worktree_path IS NOT NULL",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    let mut paths = Vec::new();
    for session in &sessions {
        if let Some((_, worktree, _)) = session_worktree_in(pool, session).await? {
            paths.push(worktree.path);
        }
    }
    let worktrees = paths.len();
    let bytes = measure(paths).await?;
    Ok(json!({ "repoId": id, "worktrees": worktrees, "bytes": bytes }))
}

async fn measure(paths: Vec<std::path::PathBuf>) -> Result<u64> {
    tokio::task::spawn_blocking(move || paths.iter().map(|path| worktrees::disk_usage(path)).sum())
        .await
        .map_err(|error| AppError::Agent(format!("disk measure failed: {error}")))
}
