use super::{events, ledger, now, stamp, StoreError};
use rushdino_common::PilotBudget;
use serde_json::{json, Value};
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};

pub(super) async fn lookup_replay(
    pool: &SqlitePool,
    owner: &str,
    work_id: &str,
    command_id: &str,
    digest: &str,
) -> Result<Option<Value>, StoreError> {
    let row = sqlx::query(
        "SELECT payload_digest, response_json FROM orchestration_command_receipts \
         WHERE owner_id = ? AND work_id = ? AND command_id = ?",
    )
    .bind(owner)
    .bind(work_id)
    .bind(command_id)
    .fetch_optional(pool)
    .await?;
    row.map(|row| {
        let previous: String = row.try_get("payload_digest")?;
        if previous != digest {
            return Err(StoreError::conflict("command_content_conflict"));
        }
        let raw: String = row.try_get("response_json")?;
        let mut response: Value =
            serde_json::from_str(&raw).map_err(|_| StoreError::Corrupt("receipt response"))?;
        response["replayed"] = Value::Bool(true);
        Ok(response)
    })
    .transpose()
}

pub(super) async fn get_receipt(
    pool: &SqlitePool,
    owner: &str,
    work_id: &str,
    command_id: &str,
) -> Result<Option<Value>, StoreError> {
    let raw: Option<String> = sqlx::query_scalar(
        "SELECT response_json FROM orchestration_command_receipts \
         WHERE owner_id = ? AND work_id = ? AND command_id = ?",
    )
    .bind(owner)
    .bind(work_id)
    .bind(command_id)
    .fetch_optional(pool)
    .await?;
    raw.map(|encoded| {
        serde_json::from_str(&encoded).map_err(|_| StoreError::Corrupt("receipt response"))
    })
    .transpose()
}

pub(super) async fn get_work(
    pool: &SqlitePool,
    owner: &str,
    work_id: &str,
) -> Result<Option<Value>, StoreError> {
    let mut tx = pool.begin().await?;
    let row = sqlx::query(
        "SELECT work_id, request, objective, criteria_json, workspace_profile_id, base_ref, \
                base_commit, scope_profile_id, budget_profile_id, conversation_id, \
                policy_snapshot_json, budget_limits_json, deadline_at, state, reason, \
                work_version, event_cursor, run_id, revision_id, created_at, updated_at \
         FROM orchestration_works WHERE owner_id = ? AND work_id = ?",
    )
    .bind(owner)
    .bind(work_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(row) = row else {
        tx.commit().await?;
        return Ok(None);
    };
    let budget: PilotBudget = super::decode(row.try_get("budget_limits_json")?, "budget snapshot")?;
    let budget_summary = ledger::summary_tx(&mut tx, owner, work_id, &budget).await?;
    let mut snapshot = snapshot(row, budget_summary)?;
    snapshot["cancellation"] =
        super::cancellation::cancellation_tx(&mut tx, owner, work_id).await?;
    tx.commit().await?;
    Ok(Some(snapshot))
}

fn snapshot(row: SqliteRow, budget_summary: Value) -> Result<Value, StoreError> {
    Ok(json!({
        "schemaVersion": 1,
        "workId": row.try_get::<String, _>("work_id")?,
        "request": row.try_get::<String, _>("request")?,
        "objective": row.try_get::<Option<String>, _>("objective")?,
        "criteria": super::decode::<Value>(row.try_get("criteria_json")?, "criteria")?,
        "workspaceProfileId": row.try_get::<String, _>("workspace_profile_id")?,
        "baseRef": row.try_get::<String, _>("base_ref")?,
        "baseCommit": row.try_get::<String, _>("base_commit")?,
        "scopeProfileId": row.try_get::<String, _>("scope_profile_id")?,
        "budgetProfileId": row.try_get::<String, _>("budget_profile_id")?,
        "conversationId": row.try_get::<Option<String>, _>("conversation_id")?,
        "policySnapshot": super::decode::<Value>(row.try_get("policy_snapshot_json")?, "policy snapshot")?,
        "deadline": row.try_get::<String, _>("deadline_at")?,
        "state": row.try_get::<String, _>("state")?,
        "reason": row.try_get::<String, _>("reason")?,
        "workVersion": row.try_get::<i64, _>("work_version")?,
        "eventCursor": row.try_get::<i64, _>("event_cursor")?,
        "runId": row.try_get::<Option<String>, _>("run_id")?,
        "revisionId": row.try_get::<Option<String>, _>("revision_id")?,
        "createdAt": row.try_get::<String, _>("created_at")?,
        "updatedAt": row.try_get::<String, _>("updated_at")?,
        "budget": budget_summary,
    }))
}

pub(super) async fn list_events(
    pool: &SqlitePool,
    owner: &str,
    work_id: &str,
    after_cursor: u64,
    limit: u32,
) -> Result<Option<Value>, StoreError> {
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM orchestration_works WHERE owner_id = ? AND work_id = ?)",
    )
    .bind(owner)
    .bind(work_id)
    .fetch_one(pool)
    .await?;
    if !exists {
        return Ok(None);
    }
    let rows = sqlx::query(
        "SELECT cursor, event_type, schema_version, payload_json, created_at \
         FROM orchestration_events WHERE owner_id = ? AND work_id = ? AND cursor > ? \
         ORDER BY cursor ASC LIMIT ?",
    )
    .bind(owner)
    .bind(work_id)
    .bind(i64::try_from(after_cursor).unwrap_or(i64::MAX))
    .bind(i64::from(limit.clamp(1, 200)))
    .fetch_all(pool)
    .await?;
    let mut items = Vec::with_capacity(rows.len());
    let mut next_cursor = after_cursor;
    for row in rows {
        let cursor: i64 = row.try_get("cursor")?;
        next_cursor = u64::try_from(cursor).map_err(|_| StoreError::Corrupt("event cursor"))?;
        items.push(json!({
            "cursor": cursor,
            "type": row.try_get::<String, _>("event_type")?,
            "schemaVersion": row.try_get::<i64, _>("schema_version")?,
            "payload": super::decode::<Value>(row.try_get("payload_json")?, "event payload")?,
            "createdAt": row.try_get::<String, _>("created_at")?,
        }));
    }
    Ok(Some(json!({"items": items, "nextCursor": next_cursor})))
}

pub(super) async fn expire_waiting_work(
    pool: &SqlitePool,
    owner: &str,
    work_id: &str,
) -> Result<(), StoreError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let at = stamp(now());
    let changed = sqlx::query(
        "UPDATE orchestration_works \
         SET state = 'failed', reason = 'budget_exhausted', work_version = work_version + 1, \
             event_cursor = event_cursor + 1, updated_at = ? \
         WHERE owner_id = ? AND work_id = ? \
           AND state IN ('waiting_for_connection', 'waiting_for_input', 'verifying') \
           AND NOT EXISTS (SELECT 1 FROM orchestration_graph_revisions g WHERE g.work_id=orchestration_works.work_id) \
           AND deadline_at <= ? \
           AND NOT EXISTS (SELECT 1 FROM orchestration_budget_ledger b \
                           WHERE b.owner_id = orchestration_works.owner_id \
                             AND b.work_id = orchestration_works.work_id \
                             AND b.status IN ('reserved', 'unknown'))",
    )
    .bind(&at)
    .bind(owner)
    .bind(work_id)
    .bind(&at)
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() == 1 {
        sqlx::query("UPDATE orchestration_runs SET state='failed',updated_at=? WHERE owner_id=? AND work_id=? AND state IN ('scheduled','verifying')").bind(&at).bind(owner).bind(work_id).execute(&mut *tx).await?;
        let cursor: i64 = sqlx::query_scalar(
            "SELECT event_cursor FROM orchestration_works WHERE owner_id = ? AND work_id = ?",
        )
        .bind(owner)
        .bind(work_id)
        .fetch_one(&mut *tx)
        .await?;
        let cursor = u64::try_from(cursor).map_err(|_| StoreError::Corrupt("event cursor"))?;
        events::append_tx(
            &mut tx,
            owner,
            work_id,
            cursor,
            "work_deadline_expired",
            &json!({"workId": work_id, "state": "failed", "reason": "budget_exhausted"}),
            &at,
        )
        .await?;
    }
    tx.commit().await?;
    Ok(())
}
