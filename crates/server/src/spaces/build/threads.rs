//! Threads of a Build Session and the Overview counts read from its board tasks
//! (docs/features/spaces.md#threads-and-progress).

use std::sync::Arc;

use serde::Serialize;
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};
use uuid::Uuid;

use rushdino_agent::{AgentRuntime, BotTask, BotTaskStatus, BotTaskStore};
use rushdino_common::{error::RefusalKind, AppError, Result};

use super::{load_session_by_id, now_iso, BuildSession};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildThread {
    pub id: String,
    pub session_id: String,
    pub name: String,
    pub description: String,
    pub position: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy)]
pub struct ThreadAuthor<'a> {
    pub actor_id: &'a str,
    pub mission_id: Option<&'a str>,
}

#[derive(Debug, Default)]
pub struct ThreadChange {
    pub name: Option<String>,
    pub description: Option<String>,
    pub position: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadState {
    Moving,
    NotStarted,
    Blocked,
    Done,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverviewTask {
    pub id: String,
    pub title: String,
    pub status: BotTaskStatus,
    pub assigned_agent: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunningTask {
    pub id: String,
    pub title: String,
    pub status: BotTaskStatus,
    pub assigned_agent: Option<String>,
    pub thread_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverviewProgress {
    pub done: usize,
    pub total: usize,
    pub review: usize,
    pub blocked: usize,
    pub threads_open: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverviewThread {
    pub id: String,
    pub name: String,
    pub description: String,
    pub position: i64,
    pub state: ThreadState,
    pub done: usize,
    pub total: usize,
    pub tasks: Vec<OverviewTask>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverviewOther {
    pub state: ThreadState,
    pub done: usize,
    pub total: usize,
    pub tasks: Vec<OverviewTask>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildOverview {
    pub running: Vec<RunningTask>,
    pub progress: OverviewProgress,
    pub threads: Vec<OverviewThread>,
    pub other: Option<OverviewOther>,
}

/// The label that files a session task under a thread.
pub const THREAD_LABEL_PREFIX: &str = "build-thread:";
/// Only Dino (`main`) names a session's threads.
const THREAD_WRITER: &str = "main";
const MAX_THREADS: i64 = 12;
const MAX_NAME_CHARS: usize = 40;
const MAX_DESCRIPTION_CHARS: usize = 280;

/// Counts the Overview block of session `session_id` from its threads and the board's tasks.
/// Tasks without the session's `build:<id>` label are ignored; a task belongs to the earliest
/// thread in the order whose `build-thread:<id>` label it carries, else to Other.
pub fn overview_from(
    session_id: &str,
    threads: &[BuildThread],
    tasks: &[BotTask],
) -> BuildOverview {
    let mut threads: Vec<&BuildThread> = threads.iter().collect();
    threads.sort_by(|a, b| {
        (a.position, &a.created_at, &a.id).cmp(&(b.position, &b.created_at, &b.id))
    });
    let session_label = format!("build:{session_id}");
    let mut tasks: Vec<&BotTask> = tasks
        .iter()
        .filter(|task| task.labels.iter().any(|label| label == &session_label))
        .collect();
    tasks.sort_by_key(|task| task.position);

    let mut by_thread: Vec<Vec<&BotTask>> = vec![Vec::new(); threads.len()];
    let mut other: Vec<&BotTask> = Vec::new();
    for task in tasks {
        let slot = task
            .labels
            .iter()
            .filter_map(|label| label.strip_prefix(THREAD_LABEL_PREFIX))
            .filter_map(|id| threads.iter().position(|thread| thread.id == id))
            .min();
        match slot {
            Some(index) => by_thread[index].push(task),
            None => other.push(task),
        }
    }

    let mut progress = OverviewProgress::default();
    let mut running = Vec::new();
    let groups = by_thread
        .iter()
        .zip(threads.iter().map(|thread| Some(thread.id.as_str())))
        .chain(std::iter::once((&other, None)));
    for (group, thread_id) in groups {
        for task in group {
            progress.total += 1;
            match task.status {
                BotTaskStatus::Done => progress.done += 1,
                BotTaskStatus::Review => progress.review += 1,
                BotTaskStatus::Blocked => progress.blocked += 1,
                BotTaskStatus::Backlog | BotTaskStatus::InProgress => {}
            }
            if matches!(
                task.status,
                BotTaskStatus::InProgress | BotTaskStatus::Review
            ) {
                running.push(RunningTask {
                    id: task.id.clone(),
                    title: task.title.clone(),
                    status: task.status,
                    assigned_agent: task.assigned_agent.clone(),
                    thread_id: thread_id.map(str::to_owned),
                });
            }
        }
    }

    let threads: Vec<OverviewThread> = threads
        .iter()
        .zip(&by_thread)
        .map(|(thread, group)| OverviewThread {
            id: thread.id.clone(),
            name: thread.name.clone(),
            description: thread.description.clone(),
            position: thread.position,
            state: state_of(group),
            done: done_count(group),
            total: group.len(),
            tasks: group.iter().map(|task| overview_task(task)).collect(),
        })
        .collect();
    progress.threads_open = threads
        .iter()
        .filter(|thread| thread.state != ThreadState::Done)
        .count();
    let other = (!other.is_empty()).then(|| OverviewOther {
        state: state_of(&other),
        done: done_count(&other),
        total: other.len(),
        tasks: other.iter().map(|task| overview_task(task)).collect(),
    });
    BuildOverview {
        running,
        progress,
        threads,
        other,
    }
}

fn overview_task(task: &BotTask) -> OverviewTask {
    OverviewTask {
        id: task.id.clone(),
        title: task.title.clone(),
        status: task.status,
        assigned_agent: task.assigned_agent.clone(),
    }
}

fn done_count(tasks: &[&BotTask]) -> usize {
    tasks
        .iter()
        .filter(|task| task.status == BotTaskStatus::Done)
        .count()
}

fn state_of(tasks: &[&BotTask]) -> ThreadState {
    let has = |status| tasks.iter().any(|task| task.status == status);
    if !tasks.is_empty() && tasks.iter().all(|task| task.status == BotTaskStatus::Done) {
        ThreadState::Done
    } else if has(BotTaskStatus::InProgress) || has(BotTaskStatus::Review) {
        ThreadState::Moving
    } else if has(BotTaskStatus::Blocked) {
        ThreadState::Blocked
    } else if has(BotTaskStatus::Done) {
        ThreadState::Moving
    } else {
        ThreadState::NotStarted
    }
}

fn ensure_writer(session: &BuildSession, author: ThreadAuthor<'_>) -> Result<()> {
    if author.actor_id == THREAD_WRITER && author.mission_id == Some(session.mission_id.as_str()) {
        return Ok(());
    }
    Err(AppError::Refused {
        kind: RefusalKind::Forbidden,
        code: "thread_writer_not_dino",
        message: "only Dino, working on this session's mission, names its threads".into(),
    })
}

fn valid_name(raw: &str) -> Result<String> {
    let name = raw.trim();
    let chars = name.chars().count();
    if chars == 0 || chars > MAX_NAME_CHARS || name.chars().any(char::is_control) {
        return Err(AppError::Refused {
            kind: RefusalKind::Invalid,
            code: "thread_name_invalid",
            message: format!("a thread name is 1-{MAX_NAME_CHARS} characters on one line"),
        });
    }
    Ok(name.to_owned())
}

fn valid_description(raw: &str) -> Result<String> {
    let description = raw.trim();
    if description.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(AppError::Refused {
            kind: RefusalKind::Invalid,
            code: "thread_description_too_long",
            message: format!("a thread description is at most {MAX_DESCRIPTION_CHARS} characters"),
        });
    }
    Ok(description.to_owned())
}

fn row_to_thread(row: SqliteRow) -> Result<BuildThread> {
    Ok(BuildThread {
        id: row.try_get("id")?,
        session_id: row.try_get("session_id")?,
        name: row.try_get("name")?,
        description: row.try_get("description")?,
        position: row.try_get("position")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

const SELECT_THREADS: &str =
    "SELECT id, session_id, name, description, position, created_at, updated_at \
     FROM build_threads WHERE session_id = ?1 ORDER BY position ASC, created_at ASC, id ASC";

/// A session's threads in their order.
pub async fn list_threads(pool: &SqlitePool, session_id: &str) -> Result<Vec<BuildThread>> {
    let rows = sqlx::query(SELECT_THREADS)
        .bind(session_id)
        .fetch_all(pool)
        .await?;
    rows.into_iter().map(row_to_thread).collect()
}

async fn renumber(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    ids: &[String],
    now: &str,
) -> Result<()> {
    for (position, id) in ids.iter().enumerate() {
        sqlx::query(
            "UPDATE build_threads SET position = ?1, updated_at = ?2 WHERE id = ?3 AND position != ?1",
        )
        .bind(position as i64)
        .bind(now)
        .bind(id)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

async fn thread_ids(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    session_id: &str,
) -> Result<Vec<String>> {
    let rows = sqlx::query(SELECT_THREADS)
        .bind(session_id)
        .fetch_all(&mut **tx)
        .await?;
    rows.into_iter()
        .map(|row| row.try_get("id").map_err(Into::into))
        .collect()
}

fn unknown_thread(thread_id: &str) -> AppError {
    AppError::NotFound(format!("unknown thread in this session: {thread_id}"))
}

/// Adds a thread at the end of the session's order. Dino only; at most 12 per session.
pub async fn create_thread(
    pool: &SqlitePool,
    session: &BuildSession,
    author: ThreadAuthor<'_>,
    name: &str,
    description: &str,
) -> Result<BuildThread> {
    ensure_writer(session, author)?;
    let name = valid_name(name)?;
    let description = valid_description(description)?;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM build_threads WHERE session_id = ?1")
        .bind(&session.id)
        .fetch_one(&mut *tx)
        .await?;
    if count >= MAX_THREADS {
        return Err(AppError::Refused {
            kind: RefusalKind::Conflict,
            code: "thread_limit",
            message: format!("a session has at most {MAX_THREADS} threads"),
        });
    }
    let now = now_iso();
    let row = sqlx::query(
        "INSERT INTO build_threads (id, session_id, name, description, position, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6) \
         RETURNING id, session_id, name, description, position, created_at, updated_at",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&session.id)
    .bind(&name)
    .bind(&description)
    .bind(count)
    .bind(&now)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    row_to_thread(row)
}

/// Renames, redescribes or moves one of the session's threads. Dino only.
pub async fn update_thread(
    pool: &SqlitePool,
    session: &BuildSession,
    author: ThreadAuthor<'_>,
    thread_id: &str,
    change: ThreadChange,
) -> Result<BuildThread> {
    ensure_writer(session, author)?;
    let name = change.name.as_deref().map(valid_name).transpose()?;
    let description = change
        .description
        .as_deref()
        .map(valid_description)
        .transpose()?;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let mut ids = thread_ids(&mut tx, &session.id).await?;
    let index = ids
        .iter()
        .position(|id| id == thread_id)
        .ok_or_else(|| unknown_thread(thread_id))?;
    let now = now_iso();
    sqlx::query(
        "UPDATE build_threads SET name = COALESCE(?1, name), description = COALESCE(?2, description), \
         updated_at = ?3 WHERE id = ?4",
    )
    .bind(name)
    .bind(description)
    .bind(&now)
    .bind(thread_id)
    .execute(&mut *tx)
    .await?;
    if let Some(position) = change.position {
        let id = ids.remove(index);
        let target = usize::try_from(position.max(0)).unwrap_or(0).min(ids.len());
        ids.insert(target, id);
    }
    renumber(&mut tx, &ids, &now).await?;
    let row = sqlx::query(
        "SELECT id, session_id, name, description, position, created_at, updated_at \
         FROM build_threads WHERE id = ?1",
    )
    .bind(thread_id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    row_to_thread(row)
}

/// Removes one of the session's threads; its tasks stay on the board and fall into Other.
pub async fn delete_thread(
    pool: &SqlitePool,
    session: &BuildSession,
    author: ThreadAuthor<'_>,
    thread_id: &str,
) -> Result<()> {
    ensure_writer(session, author)?;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let deleted = sqlx::query("DELETE FROM build_threads WHERE id = ?1 AND session_id = ?2")
        .bind(thread_id)
        .bind(&session.id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if deleted == 0 {
        return Err(unknown_thread(thread_id));
    }
    let ids = thread_ids(&mut tx, &session.id).await?;
    renumber(&mut tx, &ids, &now_iso()).await?;
    tx.commit().await?;
    Ok(())
}

/// The Overview block of one session: its threads and the board's tasks, counted.
pub async fn load_overview(
    pool: &Arc<SqlitePool>,
    runtime: &AgentRuntime,
    session_id: &str,
) -> Result<BuildOverview> {
    let session = load_session_by_id(pool, runtime, session_id).await?;
    let threads = list_threads(pool, &session.id).await?;
    let tasks = BotTaskStore::new(pool.clone())
        .list(None, None, None)
        .await?;
    Ok(overview_from(&session.id, &threads, &tasks))
}

#[cfg(test)]
#[path = "threads_tests.rs"]
mod tests;
