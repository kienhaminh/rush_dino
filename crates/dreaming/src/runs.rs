//! Dream runs.
use chrono::Utc;
use serde::Serialize;
use sqlx::{sqlite::SqliteRow, Row, Sqlite, SqlitePool, Transaction};
use uuid::Uuid;

use rushdino_common::{AppError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DreamStatus {
    Completed,
    Skipped,
    Failed,
}

impl DreamStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Skipped => "skipped",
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

/// Counts edits in the same transaction that writes their journal entries.
pub(crate) async fn count_operations(
    tx: &mut Transaction<'_, Sqlite>,
    id: &str,
    operations: i64,
) -> Result<()> {
    sqlx::query("UPDATE dream_runs SET operations=operations+?2 WHERE id=?1")
        .bind(id)
        .bind(operations)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Marks dreams left running by a stopped server as interrupted.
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

/// When the last scheduled or manual dream started, if any did.
pub async fn last_started(pool: &SqlitePool) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT started_at FROM dream_runs ORDER BY started_at DESC LIMIT 1")
            .fetch_optional(pool)
            .await?,
    )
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
