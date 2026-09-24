use super::{events, now, stamp, StoreError};
use chrono::Duration;
use rushdino_common::{orchestration::canonical_digest, CreateWorkCommand, PilotBudget};
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

pub(super) async fn create_work(
    pool: &SqlitePool,
    owner: &str,
    command: &CreateWorkCommand,
    digest: &str,
    admitted_snapshot: &Value,
    budget: &PilotBudget,
    base_commit: &str,
) -> Result<Value, StoreError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    if let Some(replay) = lookup_replay_tx(&mut tx, owner, command, digest).await? {
        tx.commit().await?;
        return Ok(replay);
    }

    validate_create(command, digest, budget, base_commit)?;
    let own_work_exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM orchestration_works WHERE work_id = ? AND owner_id = ?)",
    )
    .bind(&command.work_id)
    .bind(owner)
    .fetch_optional(&mut *tx)
    .await?
    .unwrap_or(false);
    if own_work_exists {
        return Err(StoreError::conflict("work_id_exists"));
    }
    let foreign_work_exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM orchestration_works WHERE work_id = ? AND owner_id <> ?)",
    )
    .bind(&command.work_id)
    .bind(owner)
    .fetch_one(&mut *tx)
    .await?;
    if foreign_work_exists {
        return Err(StoreError::NotFound);
    }

    let admitted_at = now();
    let wall = i64::try_from(budget.max_wall_time_seconds)
        .map_err(|_| StoreError::invalid("invalid_budget"))?;
    let deadline_text = stamp(admitted_at + Duration::seconds(wall));
    let budget_json =
        serde_json::to_string(budget).map_err(|_| StoreError::invalid("invalid_budget"))?;
    let snapshot_json = serde_json::to_string(admitted_snapshot)
        .map_err(|_| StoreError::invalid("invalid_policy_snapshot"))?;
    let criteria_json = serde_json::to_string(&command.criteria)
        .map_err(|_| StoreError::invalid("invalid_work"))?;
    let receipt_id = uuid::Uuid::new_v4().to_string();
    let committed_at = stamp(admitted_at);
    let (state, reason) = if command.request.trim().is_empty() {
        ("waiting_for_input", "requirement_missing")
    } else {
        ("waiting_for_connection", "connection_not_probed")
    };
    let response = json!({
        "schemaVersion": 1,
        "receipt": {
            "receiptId": receipt_id,
            "commandId": command.command_id,
            "operation": "create_work",
            "canonicalizationVersion": 1,
            "payloadDigest": digest,
            "verdict": "accepted",
            "committedAt": committed_at,
        },
        "workId": command.work_id,
        "runId": null,
        "revisionId": null,
        "workVersion": 1,
        "eventCursor": 1,
        "replayed": false,
    });
    let response_json =
        serde_json::to_string(&response).map_err(|_| StoreError::invalid("invalid_receipt"))?;

    sqlx::query(
        "INSERT INTO orchestration_works \
         (work_id, owner_id, command_id, request, objective, criteria_json, \
          workspace_profile_id, base_ref, base_commit, scope_profile_id, budget_profile_id, \
          conversation_id, policy_snapshot_json, budget_limits_json, deadline_at, state, reason, \
          work_version, event_cursor, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, 1, ?, ?)",
    )
    .bind(&command.work_id)
    .bind(owner)
    .bind(&command.command_id)
    .bind(&command.request)
    .bind(&command.objective)
    .bind(criteria_json)
    .bind(&command.workspace_profile_id)
    .bind(&command.base_ref)
    .bind(base_commit)
    .bind(&command.scope_profile_id)
    .bind(&command.budget_profile_id)
    .bind(&command.conversation_id)
    .bind(snapshot_json)
    .bind(budget_json)
    .bind(&deadline_text)
    .bind(state)
    .bind(reason)
    .bind(&committed_at)
    .bind(&committed_at)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT INTO orchestration_command_receipts \
         (receipt_id, owner_id, work_id, command_id, operation, canonicalization_version, \
          payload_digest, verdict, response_json, committed_at) \
         VALUES (?, ?, ?, ?, 'create_work', 1, ?, 'accepted', ?, ?)",
    )
    .bind(&receipt_id)
    .bind(owner)
    .bind(&command.work_id)
    .bind(&command.command_id)
    .bind(digest)
    .bind(response_json)
    .bind(&committed_at)
    .execute(&mut *tx)
    .await?;

    events::append_tx(
        &mut tx,
        owner,
        &command.work_id,
        1,
        "work_admitted",
        &json!({
            "workId": command.work_id,
            "state": state,
            "reason": reason,
            "workVersion": 1,
            "deadline": deadline_text,
        }),
        &committed_at,
    )
    .await?;

    tx.commit().await?;
    Ok(response)
}

async fn lookup_replay_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    owner: &str,
    command: &CreateWorkCommand,
    digest: &str,
) -> Result<Option<Value>, StoreError> {
    let row = sqlx::query(
        "SELECT payload_digest, response_json FROM orchestration_command_receipts \
         WHERE owner_id = ? AND work_id = ? AND command_id = ?",
    )
    .bind(owner)
    .bind(&command.work_id)
    .bind(&command.command_id)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(row) = row else { return Ok(None) };
    let previous: String = row.try_get("payload_digest")?;
    if previous != digest {
        return Err(StoreError::conflict("command_content_conflict"));
    }
    let encoded: String = row.try_get("response_json")?;
    let mut response: Value =
        serde_json::from_str(&encoded).map_err(|_| StoreError::Corrupt("receipt response"))?;
    response["replayed"] = Value::Bool(true);
    Ok(Some(response))
}

fn validate_create(
    command: &CreateWorkCommand,
    digest: &str,
    budget: &PilotBudget,
    base_commit: &str,
) -> Result<(), StoreError> {
    let expected_digest =
        canonical_digest(command).map_err(|_| StoreError::invalid("invalid_work"))?;
    if command.schema_version != 1
        || command.expected_work_version != 0
        || command.expected_revision_id.is_some()
        || digest != expected_digest
        || base_commit.is_empty()
        || budget.max_attempts == 0
        || budget.max_tokens == 0
        || budget.max_wall_time_seconds == 0
        || budget.max_wall_time_seconds > 31_536_000
        || budget.max_planning_attempts == 0
        || budget.max_planning_attempts > budget.max_attempts
        || budget.max_active_processes == 0
        || budget.max_plan_nodes == 0
        || budget.max_output_bytes == 0
        || budget.max_output_bytes > i64::MAX as u64
        || budget.max_artifact_bytes == 0
        || budget.max_artifact_bytes > i64::MAX as u64
        || budget.max_tokens > i64::MAX as u64
        || budget
            .max_cost_usd
            .is_some_and(|value| !value.is_finite() || value <= 0.0 || value > 1_000_000_000.0)
    {
        return Err(StoreError::invalid("invalid_work_admission"));
    }
    Ok(())
}
