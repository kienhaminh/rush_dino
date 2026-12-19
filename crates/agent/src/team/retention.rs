//! Archive completed cards separately from destructive cleanup.
use chrono::{DateTime, Utc};
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, sqlx::FromRow,
)]
#[serde(rename_all = "camelCase")]
pub struct Policy {
    pub archive_days: i64,
    pub trim_days: i64,
    pub delete_days: i64,
}

pub async fn policy(pool: &SqlitePool) -> Result<Policy> {
    Ok(
        sqlx::query_as("SELECT * FROM task_retention_policy WHERE id=1")
            .fetch_one(pool)
            .await?,
    )
}

pub async fn set_policy(pool: &SqlitePool, value: Policy) -> Result<Policy> {
    if !(0 < value.archive_days
        && value.archive_days < value.trim_days
        && value.trim_days < value.delete_days)
    {
        return Err(AppError::Validation(
            "Use positive days in increasing order for archive, trim and delete.".into(),
        ));
    }
    Ok(sqlx::query_as("UPDATE task_retention_policy SET archive_days=?,trim_days=?,delete_days=? WHERE id=1 RETURNING *")
        .bind(value.archive_days).bind(value.trim_days).bind(value.delete_days)
        .fetch_one(pool).await?)
}

pub async fn set_keep(pool: &SqlitePool, id: &str, keep: bool) -> Result<()> {
    let changed = sqlx::query("UPDATE bot_tasks SET keep=? WHERE id=?")
        .bind(keep)
        .bind(id)
        .execute(pool)
        .await?;
    if changed.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("unknown task: {id}")));
    }
    Ok(())
}

/// Deleted completions only. Clients add live cards from the same UTC creation window.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
    sqlx::FromRow,
)]
pub struct Stats {
    pub today: i64,
    pub last7: i64,
    pub last30: i64,
    pub all: i64,
}

pub async fn stats(pool: &SqlitePool, now: DateTime<Utc>) -> Result<Stats> {
    Ok(sqlx::query_as(
        "SELECT coalesce(sum(completed) FILTER (WHERE created_day=date(?1)),0) AS today,
                coalesce(sum(completed) FILTER (WHERE created_day BETWEEN date(?1,'-6 days') AND date(?1)),0) AS last7,
                coalesce(sum(completed) FILTER (WHERE created_day BETWEEN date(?1,'-29 days') AND date(?1)),0) AS last30,
                coalesce(sum(completed),0) AS 'all'
         FROM deleted_task_counts")
        .bind(now.to_rfc3339()).fetch_one(pool).await?)
}

// Never cascade through reviews or interrupt an assignment, a dependency or
// outstanding verification. A later manager confirmation restarts the grace period.
const ELIGIBLE: &str = "
    SELECT t.id FROM bot_tasks t
    LEFT JOIN bot_task_confirmations c ON c.task_id=t.id
    LEFT JOIN task_evidence e ON e.task_id=t.id
    WHERE t.status='completed' AND t.archived_at IS NOT NULL AND t.keep=0
      AND julianday(t.completed_at) <= julianday(?1)-?2
      AND (c.task_id IS NULL OR julianday(c.confirmed_at) <= julianday(?1)-?2)
      AND coalesce(e.verification_pending,0)=0
      AND (coalesce(t.expected_proof,'') NOT LIKE '%/pull/%'
           OR trim(t.expected_proof) IN (SELECT value FROM json_each(e.merged_json)))
      AND json_valid(t.labels_json)
      AND NOT EXISTS (SELECT 1 FROM json_each(t.labels_json)
          WHERE lower(value) IN ('dispute','disputed','verification','needs verification','needs_verification'))
      AND t.id NOT IN (SELECT parent_id FROM bot_tasks WHERE parent_id IS NOT NULL)
      AND t.id NOT IN (SELECT task_id FROM document_reviews)
      AND NOT EXISTS (SELECT 1 FROM agent_messages
          WHERE (id=t.last_message_id OR reply_to_message_id=t.last_message_id)
            AND state IN ('pending','processing'))
      AND NOT EXISTS (SELECT 1 FROM task_waits w
          WHERE (w.task_id=t.id OR w.dependency_id=t.id)
            AND (w.state IN ('waiting','overdue') OR EXISTS (
                SELECT 1 FROM agent_messages WHERE id IN (w.wake_id,w.reminder_id)
                AND state IN ('pending','processing'))))
      AND NOT EXISTS (SELECT 1 FROM bot_task_notes n WHERE n.task_id=t.id
          AND (julianday(n.created_at)>julianday(?1)-?2 OR
            (n.mentions_json LIKE '%\"operator\"%' AND NOT EXISTS (
              SELECT 1 FROM bot_task_notes a WHERE a.task_id=t.id AND a.kind='comment'
                AND a.author IN ('operator','user') AND (a.created_at,a.rowid)>(n.created_at,n.rowid)))))";

pub async fn run_once(pool: &SqlitePool, now: DateTime<Utc>) -> Result<u64> {
    // One write transaction prevents a concurrent reopen or Keep from being lost.
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let p: Policy = sqlx::query_as("SELECT * FROM task_retention_policy WHERE id=1")
        .fetch_one(&mut *tx)
        .await?;
    let now = now.to_rfc3339();
    sqlx::query("UPDATE bot_tasks SET archived_at=?1
        WHERE status='completed' AND archived_at IS NULL AND julianday(completed_at)<=julianday(?1)-?2")
        .bind(&now).bind(p.archive_days).execute(&mut *tx).await?;
    let deleted = sqlx::query(&format!("DELETE FROM bot_tasks WHERE id IN ({ELIGIBLE})"))
        .bind(&now)
        .bind(p.delete_days)
        .execute(&mut *tx)
        .await?;
    // Preserve the latest result comment and its entire reply chain, plus
    // structured evidence. UNION also terminates on malformed cyclic threads.
    sqlx::query(&format!(
        "WITH RECURSIVE candidates AS ({ELIGIBLE}),
         retained(id) AS (
            SELECT (SELECT id FROM bot_task_notes n WHERE n.task_id=c.id AND kind='comment'
                    ORDER BY created_at DESC,rowid DESC LIMIT 1) FROM candidates c
            UNION
            SELECT n.reply_to_note_id FROM retained r JOIN bot_task_notes n ON n.id=r.id
         )
         DELETE FROM bot_task_notes WHERE task_id IN (SELECT id FROM candidates)
            AND id NOT IN (SELECT id FROM retained WHERE id IS NOT NULL)"
    ))
    .bind(&now)
    .bind(p.trim_days)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(deleted.rows_affected())
}

#[cfg(test)]
#[path = "retention_tests.rs"]
mod tests;
