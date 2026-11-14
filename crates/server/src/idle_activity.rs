//! Operator-idle detection for pending Epoch maintenance.
use chrono::{DateTime, Duration, Utc};
use rushdino_common::Result;
use sqlx::SqlitePool;

/// `None` while a run is unfinished; otherwise the latest operator-activity instant
/// (messages, runs), floored at `booted`.
pub async fn operator_idle_since(
    pool: &SqlitePool,
    booted: DateTime<Utc>,
) -> Result<Option<DateTime<Utc>>> {
    let active: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM runtime_runs WHERE state NOT IN ('completed','failed','aborted')) \
         OR EXISTS(SELECT 1 FROM agent_messages WHERE state IN ('pending','processing'))",
    )
    .fetch_one(pool)
    .await?;
    if active {
        return Ok(None);
    }
    let last: Option<String> = sqlx::query_scalar(
        "SELECT (SELECT at FROM ( \
           SELECT updated_at AS at FROM runtime_runs \
           UNION ALL SELECT created_at AS at FROM messages \
             WHERE conversation_id IN (SELECT id FROM conversations WHERE owner_id='local') \
         ) ORDER BY julianday(at) DESC LIMIT 1)",
    )
    .fetch_one(pool)
    .await?;
    let since = last
        .and_then(|last| DateTime::parse_from_rfc3339(&last).ok())
        .map(|last| last.with_timezone(&Utc))
        .map_or(booted, |last| last.max(booted));
    Ok(Some(since))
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
