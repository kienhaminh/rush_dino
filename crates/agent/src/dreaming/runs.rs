//! Dream runs and checkpoints.
use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::{sqlite::SqliteRow, Row, Sqlite, SqlitePool, Transaction};
use uuid::Uuid;

use rushdino_common::{AppError, Result};

/// How a dream ended. A run-wide constraint such as its spend budget can defer a dream.
/// An individual evaluation waiting for retry can belong to a completed dream.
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
    pub trigger: String,
    pub status: String,
    pub detail: Option<String>,
    /// Observations this dream extracted.
    pub observations: i64,
    /// Operations this dream wrote.
    pub operations: i64,
    pub tokens: i64,
    pub trace_id: Option<String>,
    pub started_at: String,
    pub finished_at: Option<String>,
}

/// Where dreams stopped reading, by rowid or sequence.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Checkpoint {
    pub message_rowid: i64,
    pub tool_rowid: i64,
    pub observation_sequence: i64,
}

const COLUMNS: &str =
    "id,trigger,status,detail,observations,operations,tokens,trace_id,started_at,finished_at";

pub(crate) async fn begin(pool: &SqlitePool) -> Result<DreamRun> {
    let id = Uuid::new_v4().to_string();
    let inserted = sqlx::query(
        "INSERT INTO dream_runs (id,trigger,status,started_at) VALUES (?1,?2,'running',?3)",
    )
    .bind(&id)
    .bind("schedule")
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await;
    match inserted {
        Ok(_) => get(pool, &id).await,
        Err(sqlx::Error::Database(error)) if error.is_unique_violation() => {
            Err(AppError::Conflict("a dream is already running".to_owned()))
        }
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
        "UPDATE dream_runs SET status=?2, detail=?3, finished_at=?4 \
         WHERE id=?1 AND status='running'",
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

/// Tokens already recorded by all stages, including individual model judgments.
pub(super) async fn spent(pool: &SqlitePool, id: &str) -> Result<u64> {
    let tokens: i64 = sqlx::query_scalar("SELECT tokens FROM dream_runs WHERE id=?1")
        .bind(id)
        .fetch_one(pool)
        .await?;
    Ok(u64::try_from(tokens).unwrap_or(0))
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

/// Dreams, newest first.
pub async fn list(pool: &SqlitePool, limit: i64) -> Result<Vec<DreamRun>> {
    sqlx::query(&format!(
        "SELECT {COLUMNS} FROM dream_runs ORDER BY started_at DESC, rowid DESC LIMIT ?"
    ))
    .bind(limit)
    .fetch_all(pool)
    .await?
    .iter()
    .map(map_run)
    .collect()
}

/// A pending skill review, suitable for opening the review.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingSkillReview {
    pub id: String,
    pub skill: String,
    pub rationale: String,
    pub created_at: String,
}

/// Pending skill reviews. Decisions remove them from this list.
pub async fn pending_skill_reviews(pool: &SqlitePool) -> Result<Vec<PendingSkillReview>> {
    let rows = sqlx::query(
        "SELECT id,skill,rationale,created_at FROM dream_skill_proposals \
         WHERE status='proposed' ORDER BY created_at DESC, id DESC",
    )
    .fetch_all(pool)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(PendingSkillReview {
                id: row.try_get("id")?,
                skill: row.try_get("skill")?,
                rationale: row.try_get("rationale")?,
                created_at: row.try_get("created_at")?,
            })
        })
        .collect()
}

/// When the last scheduled or manual dream started, if any did.
pub async fn last_started(pool: &SqlitePool) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT started_at FROM dream_runs ORDER BY started_at DESC LIMIT 1")
            .fetch_optional(pool)
            .await?,
    )
}

pub(crate) async fn checkpoint(pool: &SqlitePool) -> Result<Checkpoint> {
    let row = sqlx::query(
        "SELECT message_rowid,tool_rowid,observation_sequence FROM dream_checkpoints WHERE singleton=1",
    )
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

/// Moves the checkpoint forward, never back.
pub(crate) async fn advance(tx: &mut Transaction<'_, Sqlite>, to: Checkpoint) -> Result<()> {
    sqlx::query(
        "INSERT INTO dream_checkpoints (singleton,message_rowid,tool_rowid,observation_sequence,updated_at) \
         VALUES (1,?1,?2,?3,?4) ON CONFLICT(singleton) DO UPDATE SET \
         message_rowid=MAX(message_rowid,excluded.message_rowid), \
         tool_rowid=MAX(tool_rowid,excluded.tool_rowid), \
         observation_sequence=MAX(observation_sequence,excluded.observation_sequence), \
         updated_at=excluded.updated_at",
    )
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
        trigger: row.try_get("trigger")?,
        status: row.try_get("status")?,
        detail: row.try_get("detail")?,
        observations: row.try_get("observations")?,
        operations: row.try_get("operations")?,
        tokens: row.try_get("tokens")?,
        trace_id: row.try_get("trace_id")?,
        started_at: row.try_get("started_at")?,
        finished_at: row.try_get("finished_at")?,
    })
}

/// The last Main reply dreams measured, by message rowid.
pub(crate) async fn measured_rowid(pool: &SqlitePool) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT measured_rowid FROM dream_checkpoints WHERE singleton=1")
            .fetch_optional(pool)
            .await?
            .unwrap_or(0),
    )
}

/// Moves the measured reply forward, never back.
pub(crate) async fn advance_measured(tx: &mut Transaction<'_, Sqlite>, rowid: i64) -> Result<()> {
    sqlx::query(
        "INSERT INTO dream_checkpoints (singleton,measured_rowid,updated_at) VALUES (1,?1,?2) \
         ON CONFLICT(singleton) DO UPDATE SET measured_rowid=MAX(measured_rowid,excluded.measured_rowid), \
         updated_at=excluded.updated_at",
    )
    .bind(rowid)
    .bind(Utc::now().to_rfc3339())
    .execute(&mut **tx)
    .await?;
    Ok(())
}
