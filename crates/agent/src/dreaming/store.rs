//! SQLite store for `dream_runs` history and per-day schedule deduplication.
use std::str::FromStr;

use chrono::{DateTime, Local, NaiveDate, Utc};
use rushdino_common::{AppError, Result, db};
use sqlx::{Row, SqlitePool, sqlite::SqliteRow};
use uuid::Uuid;

use super::types::{DreamRun, DreamStatus};

/// Persists nightly and manual dream run audit records in `dream_runs`.
#[derive(Clone)]
pub struct DreamStore {
    pool: SqlitePool,
}

impl DreamStore {
    pub async fn from_pool(pool: SqlitePool) -> Result<Self> {
        db::run_migrations(&pool).await?;
        Ok(Self { pool })
    }

    /// Inserts a new `running` dream record and returns it.
    pub async fn begin(&self) -> Result<DreamRun> {
        let id = Uuid::new_v4().to_string();
        let now = Utc::now();
        sqlx::query(
            "INSERT INTO dream_runs
             (id, status, episodes_processed, rules_upserted, memories_pruned, summary, started_at, finished_at)
             VALUES (?1, 'running', 0, 0, 0, NULL, ?2, NULL)",
        )
        .bind(&id)
        .bind(now.to_rfc3339())
        .execute(&self.pool)
        .await?;

        Ok(DreamRun {
            id,
            status: DreamStatus::Running,
            episodes_processed: 0,
            rules_upserted: 0,
            memories_pruned: 0,
            summary: None,
            started_at: now,
            finished_at: None,
        })
    }

    /// Marks an existing dream run finished with final counts and summary.
    pub async fn finish(
        &self,
        id: &str,
        status: DreamStatus,
        episodes_processed: usize,
        rules_upserted: usize,
        memories_pruned: usize,
        summary: Option<&str>,
    ) -> Result<DreamRun> {
        let finished_at = Utc::now();
        sqlx::query(
            "UPDATE dream_runs
             SET status = ?1,
                 episodes_processed = ?2,
                 rules_upserted = ?3,
                 memories_pruned = ?4,
                 summary = ?5,
                 finished_at = ?6
             WHERE id = ?7",
        )
        .bind(status.as_str())
        .bind(i64::try_from(episodes_processed).unwrap_or(i64::MAX))
        .bind(i64::try_from(rules_upserted).unwrap_or(i64::MAX))
        .bind(i64::try_from(memories_pruned).unwrap_or(i64::MAX))
        .bind(summary)
        .bind(finished_at.to_rfc3339())
        .bind(id)
        .execute(&self.pool)
        .await?;

        self.get(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("dream run '{id}' not found")))
    }

    /// Fetches one dream run by ID.
    pub async fn get(&self, id: &str) -> Result<Option<DreamRun>> {
        let row = sqlx::query(
            "SELECT id, status, episodes_processed, rules_upserted, memories_pruned, summary, started_at, finished_at
             FROM dream_runs WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        row.map(row_to_run).transpose()
    }

    /// Returns the most recently completed dream run (used as the `since` watermark).
    pub async fn latest_completed(&self) -> Result<Option<DreamRun>> {
        let row = sqlx::query(
            "SELECT id, status, episodes_processed, rules_upserted, memories_pruned, summary, started_at, finished_at
             FROM dream_runs
             WHERE status = 'completed'
             ORDER BY finished_at DESC, started_at DESC
             LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await?;
        row.map(row_to_run).transpose()
    }

    /// Lists recent dream runs, newest first.
    pub async fn list_recent(&self, limit: usize) -> Result<Vec<DreamRun>> {
        let limit = i64::try_from(limit.clamp(1, 100)).unwrap_or(20);
        let rows = sqlx::query(
            "SELECT id, status, episodes_processed, rules_upserted, memories_pruned, summary, started_at, finished_at
             FROM dream_runs
             ORDER BY started_at DESC
             LIMIT ?1",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(row_to_run).collect()
    }

    /// Returns `true` if a `completed` or `skipped` dream already started on `local_date`.
    pub async fn ran_on_local_date(&self, local_date: NaiveDate) -> Result<bool> {
        let recent = self.list_recent(10).await?;
        Ok(recent.iter().any(|run| {
            matches!(run.status, DreamStatus::Completed | DreamStatus::Skipped)
                && run.started_at.with_timezone(&Local).date_naive() == local_date
        }))
    }
}

fn row_to_run(row: SqliteRow) -> Result<DreamRun> {
    let status_raw: String = row.try_get("status")?;
    let started_raw: String = row.try_get("started_at")?;
    let finished_raw: Option<String> = row.try_get("finished_at")?;
    let episodes: i64 = row.try_get("episodes_processed")?;
    let rules: i64 = row.try_get("rules_upserted")?;
    let pruned: i64 = row.try_get("memories_pruned")?;

    Ok(DreamRun {
        id: row.try_get("id")?,
        status: DreamStatus::from_str(&status_raw)?,
        episodes_processed: usize::try_from(episodes).unwrap_or(0),
        rules_upserted: usize::try_from(rules).unwrap_or(0),
        memories_pruned: usize::try_from(pruned).unwrap_or(0),
        summary: row.try_get("summary")?,
        started_at: parse_ts(&started_raw)?,
        finished_at: finished_raw.as_deref().map(parse_ts).transpose()?,
    })
}

fn parse_ts(raw: &str) -> Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|e| AppError::Validation(format!("invalid timestamp '{raw}': {e}")))
}
