//! Operator-idle detection shared by Dreaming schedule and pending Epoch maintenance.
use chrono::{DateTime, Duration, Utc};
use rushdino_common::Result;
use sqlx::SqlitePool;

/// `None` while a run is queued or running; otherwise the latest operator-activity instant
/// (messages, runs, Telegram receipts), floored at `booted`.
pub async fn operator_idle_since(
    pool: &SqlitePool,
    booted: DateTime<Utc>,
) -> Result<Option<DateTime<Utc>>> {
    let active: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM runtime_runs WHERE state IN ('queued','running'))",
    )
    .fetch_one(pool)
    .await?;
    if active {
        return Ok(None);
    }
    let last: Option<String> = sqlx::query_scalar(
        "SELECT MAX(at) FROM ( \
           SELECT updated_at AS at FROM runtime_runs \
           UNION ALL SELECT created_at AS at FROM messages \
             WHERE conversation_id IN (SELECT id FROM conversations WHERE owner_id='local') \
         )",
    )
    .fetch_one(pool)
    .await?;
    let since = last
        .and_then(|last| DateTime::parse_from_rfc3339(&last).ok())
        .map(|last| last.with_timezone(&Utc))
        .map_or(booted, |last| last.max(booted));
    Ok(Some(since))
}

/// How long no run has been queued or running, counted from the last run's update or from
/// boot; `None` while one is active.
pub async fn runtime_idle_for(
    pool: &SqlitePool,
    booted: DateTime<Utc>,
) -> Result<Option<Duration>> {
    let Some(since) = operator_idle_since(pool, booted).await? else {
        return Ok(None);
    };
    Ok(Some(Utc::now() - since))
}

/// Whether the operator has been quiet for at least `minutes` with no active turn.
pub async fn operator_idle_for(
    pool: &SqlitePool,
    booted: DateTime<Utc>,
    minutes: u32,
) -> Result<bool> {
    let Some(since) = operator_idle_since(pool, booted).await? else {
        return Ok(false);
    };
    Ok(Utc::now() - since >= Duration::minutes(i64::from(minutes)))
}
