//! Dream runs and per-scope checkpoints.
use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::{sqlite::SqliteRow, Row, Sqlite, SqlitePool, Transaction};
use uuid::Uuid;

use rushdino_common::{AppError, Result};

/// What a dream reads and writes: Main's global conversation, or one Project, named by its id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DreamScope {
    Global,
    Project(String),
}

impl DreamScope {
    /// `global`, or a Project id.
    pub fn parse(value: &str) -> Result<Self> {
        match value.trim() {
            "global" => Ok(Self::Global),
            id if !id.is_empty()
                && id
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-')) =>
            {
                Ok(Self::Project(id.to_owned()))
            }
            other => Err(AppError::Validation(format!(
                "unknown dream scope {other}; a scope is `global` or a Project id"
            ))),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Global => "global",
            Self::Project(id) => id,
        }
    }

    /// The Project dreamed, or `None` for the global dream.
    pub fn project(&self) -> Option<&str> {
        match self {
            Self::Global => None,
            Self::Project(id) => Some(id),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DreamTrigger {
    Schedule,
    Manual,
}

impl DreamTrigger {
    fn as_str(self) -> &'static str {
        match self {
            Self::Schedule => "schedule",
            Self::Manual => "manual",
        }
    }
}

/// How a dream ended. `Deferred` left semantic changes for when evaluation is available;
/// `Interrupted` was running when the server stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DreamStatus {
    Completed,
    Skipped,
    Stopped,
    Deferred,
    Failed,
}

impl DreamStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Skipped => "skipped",
            Self::Stopped => "stopped",
            Self::Deferred => "deferred",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DreamRun {
    pub id: String,
    pub scope: String,
    pub trigger: String,
    pub status: String,
    pub detail: Option<String>,
    /// Observations this dream extracted.
    pub observations: i64,
    /// Operations this dream proposed.
    pub operations: i64,
    pub tokens: i64,
    /// Proposals this dream left waiting for the operator.
    pub approvals: i64,
    /// When the operator was notified of them; at most once per dream, never without any.
    pub notified_at: Option<String>,
    pub trace_id: Option<String>,
    pub started_at: String,
    pub finished_at: Option<String>,
}

/// Where a scope's dreams stopped reading, by rowid or sequence.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Checkpoint {
    pub message_rowid: i64,
    pub tool_rowid: i64,
    pub observation_sequence: i64,
}

const COLUMNS: &str = "id,scope,trigger,status,detail,observations,operations,tokens,approvals,\
     notified_at,trace_id,started_at,finished_at";

pub(crate) async fn begin(
    pool: &SqlitePool,
    scope: &DreamScope,
    trigger: DreamTrigger,
) -> Result<DreamRun> {
    let id = Uuid::new_v4().to_string();
    let inserted = sqlx::query(
        "INSERT INTO dream_runs (id,scope,trigger,status,started_at) VALUES (?1,?2,?3,'running',?4)",
    )
    .bind(&id)
    .bind(scope.as_str())
    .bind(trigger.as_str())
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await;
    match inserted {
        Ok(_) => get(pool, &id).await,
        Err(sqlx::Error::Database(error)) if error.is_unique_violation() => Err(
            AppError::Conflict(format!("a {} dream is already running", scope.as_str())),
        ),
        Err(error) => Err(error.into()),
    }
}

pub(crate) async fn finish(
    pool: &SqlitePool,
    id: &str,
    status: DreamStatus,
    detail: Option<&str>,
) -> Result<()> {
    sqlx::query(
        "UPDATE dream_runs SET status=?2, detail=?3, finished_at=?4, \
         notified_at=CASE WHEN approvals>0 THEN ?4 END WHERE id=?1 AND status='running'",
    )
    .bind(id)
    .bind(status.as_str())
    .bind(detail)
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

pub(crate) async fn set_trace(pool: &SqlitePool, id: &str, trace_id: &str) -> Result<()> {
    sqlx::query("UPDATE dream_runs SET trace_id=?2 WHERE id=?1")
        .bind(id)
        .bind(trace_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Adds to the dream's counters, in the transaction that wrote what they count.
pub(crate) async fn count(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    observations: i64,
    tokens: i64,
) -> Result<()> {
    sqlx::query("UPDATE dream_runs SET observations=observations+?2, tokens=tokens+?3 WHERE id=?1")
        .bind(id)
        .bind(observations)
        .bind(tokens)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Adds a batch's operations and tokens to the dream's counters, in the transaction that wrote
/// them.
pub(crate) async fn count_operations(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    operations: i64,
    tokens: i64,
) -> Result<()> {
    sqlx::query("UPDATE dream_runs SET operations=operations+?2, tokens=tokens+?3 WHERE id=?1")
        .bind(id)
        .bind(operations)
        .bind(tokens)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Adds proposals a batch left waiting for the operator, in the transaction that wrote them.
pub(crate) async fn count_approvals(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    approvals: i64,
) -> Result<()> {
    sqlx::query("UPDATE dream_runs SET approvals=approvals+?2 WHERE id=?1")
        .bind(id)
        .bind(approvals)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

static BOOTED_AT: std::sync::OnceLock<DateTime<Utc>> = std::sync::OnceLock::new();

/// Records when this server process started, before any tool can run; the server runs as one
/// process, so a tool call still `running` from before then never finishes.
pub fn mark_boot(at: DateTime<Utc>) {
    let _ = BOOTED_AT.set(at);
}

/// When this server process started, if the server recorded it.
pub(crate) fn booted_at() -> Option<DateTime<Utc>> {
    BOOTED_AT.get().copied()
}

/// Marks dreams left running by a stopped server as interrupted; their checkpoints hold.
pub async fn interrupt_stale(pool: &SqlitePool) -> Result<()> {
    sqlx::query(
        "UPDATE dream_runs SET status='interrupted', finished_at=?1 WHERE status='running'",
    )
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn get(pool: &SqlitePool, id: &str) -> Result<DreamRun> {
    let row = sqlx::query(&format!("SELECT {COLUMNS} FROM dream_runs WHERE id=?"))
        .bind(id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("dream {id}")))?;
    map_run(&row)
}

/// The scope's dreams, newest first.
pub async fn list(pool: &SqlitePool, scope: &DreamScope, limit: i64) -> Result<Vec<DreamRun>> {
    sqlx::query(&format!(
        "SELECT {COLUMNS} FROM dream_runs WHERE scope=? ORDER BY started_at DESC, rowid DESC LIMIT ?"
    ))
    .bind(scope.as_str())
    .bind(limit)
    .fetch_all(pool)
    .await?
    .iter()
    .map(map_run)
    .collect()
}

/// A pending skill review, suitable for finding its scope and opening the review.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingSkillReview {
    pub id: String,
    pub scope: String,
    pub skill: String,
    pub rationale: String,
    pub created_at: String,
}

/// Pending skill reviews across all scopes. Decisions remove them from this list.
pub async fn pending_skill_reviews(pool: &SqlitePool) -> Result<Vec<PendingSkillReview>> {
    let rows = sqlx::query(
        "SELECT id,scope,skill,rationale,created_at FROM dream_skill_proposals \
         WHERE status='proposed' ORDER BY created_at DESC, id DESC",
    )
    .fetch_all(pool)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(PendingSkillReview {
                id: row.try_get("id")?,
                scope: row.try_get("scope")?,
                skill: row.try_get("skill")?,
                rationale: row.try_get("rationale")?,
                created_at: row.try_get("created_at")?,
            })
        })
        .collect()
}

/// When the scope's last scheduled or manual dream started, if any did.
pub async fn last_started(pool: &SqlitePool, scope: &DreamScope) -> Result<Option<String>> {
    Ok(sqlx::query_scalar(
        "SELECT started_at FROM dream_runs WHERE scope=? ORDER BY started_at DESC LIMIT 1",
    )
    .bind(scope.as_str())
    .fetch_optional(pool)
    .await?)
}

pub(crate) async fn checkpoint(pool: &SqlitePool, scope: &DreamScope) -> Result<Checkpoint> {
    let row = sqlx::query(
        "SELECT message_rowid,tool_rowid,observation_sequence FROM dream_checkpoints WHERE scope=?",
    )
    .bind(scope.as_str())
    .fetch_optional(pool)
    .await?;
    Ok(match row {
        Some(row) => Checkpoint {
            message_rowid: row.try_get("message_rowid")?,
            tool_rowid: row.try_get("tool_rowid")?,
            observation_sequence: row.try_get("observation_sequence")?,
        },
        None => Checkpoint::default(),
    })
}

/// Moves the scope's checkpoint forward, never back.
pub(crate) async fn advance(
    tx: &mut Transaction<'_, Sqlite>,
    scope: &DreamScope,
    to: Checkpoint,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO dream_checkpoints (scope,message_rowid,tool_rowid,observation_sequence,updated_at) \
         VALUES (?1,?2,?3,?4,?5) ON CONFLICT(scope) DO UPDATE SET \
         message_rowid=MAX(message_rowid,excluded.message_rowid), \
         tool_rowid=MAX(tool_rowid,excluded.tool_rowid), \
         observation_sequence=MAX(observation_sequence,excluded.observation_sequence), \
         updated_at=excluded.updated_at",
    )
    .bind(scope.as_str())
    .bind(to.message_rowid)
    .bind(to.tool_rowid)
    .bind(to.observation_sequence)
    .bind(Utc::now().to_rfc3339())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

fn map_run(row: &SqliteRow) -> Result<DreamRun> {
    Ok(DreamRun {
        id: row.try_get("id")?,
        scope: row.try_get("scope")?,
        trigger: row.try_get("trigger")?,
        status: row.try_get("status")?,
        detail: row.try_get("detail")?,
        observations: row.try_get("observations")?,
        operations: row.try_get("operations")?,
        tokens: row.try_get("tokens")?,
        approvals: row.try_get("approvals")?,
        notified_at: row.try_get("notified_at")?,
        trace_id: row.try_get("trace_id")?,
        started_at: row.try_get("started_at")?,
        finished_at: row.try_get("finished_at")?,
    })
}

/// The last Main reply the scope's dreams measured, by message rowid.
pub(crate) async fn measured_rowid(pool: &SqlitePool, scope: &DreamScope) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT measured_rowid FROM dream_checkpoints WHERE scope=?")
            .bind(scope.as_str())
            .fetch_optional(pool)
            .await?
            .unwrap_or(0),
    )
}

/// Moves the scope's measured reply forward, never back.
pub(crate) async fn advance_measured(
    tx: &mut Transaction<'_, Sqlite>,
    scope: &DreamScope,
    rowid: i64,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO dream_checkpoints (scope,measured_rowid,updated_at) VALUES (?1,?2,?3) \
         ON CONFLICT(scope) DO UPDATE SET measured_rowid=MAX(measured_rowid,excluded.measured_rowid), \
         updated_at=excluded.updated_at",
    )
    .bind(scope.as_str())
    .bind(rowid)
    .bind(Utc::now().to_rfc3339())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The last question to Main the scope's dreams recorded, by sequence.
pub(crate) async fn question_sequence(pool: &SqlitePool, scope: &DreamScope) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT question_sequence FROM dream_checkpoints WHERE scope=?")
            .bind(scope.as_str())
            .fetch_optional(pool)
            .await?
            .unwrap_or(0),
    )
}

/// Moves the scope's question checkpoint forward, never back.
pub(crate) async fn advance_questions(
    tx: &mut Transaction<'_, Sqlite>,
    scope: &DreamScope,
    sequence: i64,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO dream_checkpoints (scope,question_sequence,updated_at) VALUES (?1,?2,?3) \
         ON CONFLICT(scope) DO UPDATE SET \
         question_sequence=MAX(question_sequence,excluded.question_sequence), \
         updated_at=excluded.updated_at",
    )
    .bind(scope.as_str())
    .bind(sequence)
    .bind(Utc::now().to_rfc3339())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The last Observation the scope's Library stage finished with, by sequence.
pub(crate) async fn library_sequence(pool: &SqlitePool, scope: &DreamScope) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT library_sequence FROM dream_checkpoints WHERE scope=?")
            .bind(scope.as_str())
            .fetch_optional(pool)
            .await?
            .unwrap_or(0),
    )
}

/// Moves the scope's Library checkpoint forward, never back.
pub(crate) async fn advance_library(
    tx: &mut Transaction<'_, Sqlite>,
    scope: &DreamScope,
    sequence: i64,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO dream_checkpoints (scope,library_sequence,updated_at) VALUES (?1,?2,?3) \
         ON CONFLICT(scope) DO UPDATE SET \
         library_sequence=MAX(library_sequence,excluded.library_sequence), \
         updated_at=excluded.updated_at",
    )
    .bind(scope.as_str())
    .bind(sequence)
    .bind(Utc::now().to_rfc3339())
    .execute(&mut **tx)
    .await?;
    Ok(())
}
