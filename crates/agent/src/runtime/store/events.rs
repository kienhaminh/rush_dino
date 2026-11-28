use chrono::Utc;
use sqlx::{sqlite::SqliteArguments, Row, Sqlite};
use uuid::Uuid;

use rushdino_common::Result;

use crate::runtime::types::{RunEventRecord, RunPolicySnapshot, RunState};

use super::RunStore;

impl RunStore {
    pub async fn list_events(&self, run_id: &str, limit: i64) -> Result<Vec<RunEventRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT
              id, run_id, event_type, state, tool_name, message,
              policy_decision, approval_state, sandbox_state, effective_scope, reason, created_at
            FROM runtime_run_events
            WHERE run_id = ?1
            ORDER BY created_at DESC, id DESC
            LIMIT ?2
            "#,
        )
        .bind(run_id)
        .bind(limit.max(1))
        .fetch_all(self.pool.as_ref())
        .await?;

        rows.into_iter().map(map_event_row).collect()
    }

    pub(super) async fn insert_event(
        &self,
        run_id: &str,
        event_type: &str,
        state: Option<RunState>,
        tool_name: Option<String>,
        message: Option<String>,
        policy: &RunPolicySnapshot,
    ) -> Result<()> {
        event_insert(run_id, event_type, state, tool_name, message, policy)
            .execute(self.pool.as_ref())
            .await?;
        Ok(())
    }
}

fn map_event_row(row: sqlx::sqlite::SqliteRow) -> Result<RunEventRecord> {
    Ok(RunEventRecord {
        id: row.get("id"),
        run_id: row.get("run_id"),
        event_type: row.get("event_type"),
        state: row
            .get::<Option<String>, _>("state")
            .map(|value| RunState::parse(&value))
            .transpose()?,
        tool_name: row.get("tool_name"),
        message: row.get("message"),
        policy: RunPolicySnapshot {
            decision: row.get("policy_decision"),
            approval_state: row.get("approval_state"),
            sandbox_state: row.get("sandbox_state"),
            effective_scope: row.get("effective_scope"),
            reason: row.get("reason"),
        },
        created_at: row.get("created_at"),
    })
}

pub(super) fn event_insert<'q>(
    run_id: &'q str,
    event_type: &'q str,
    state: Option<RunState>,
    tool_name: Option<String>,
    message: Option<String>,
    policy: &'q RunPolicySnapshot,
) -> sqlx::query::Query<'q, Sqlite, SqliteArguments<'q>> {
    sqlx::query(
        r#"
        INSERT INTO runtime_run_events (
          id, run_id, event_type, state, tool_name, message,
          policy_decision, approval_state, sandbox_state, effective_scope, reason, created_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
        "#,
    )
    .bind(Uuid::new_v4().to_string())
    .bind(run_id)
    .bind(event_type)
    .bind(state.map(|value| value.as_str().to_owned()))
    .bind(tool_name)
    .bind(message)
    .bind(&policy.decision)
    .bind(&policy.approval_state)
    .bind(&policy.sandbox_state)
    .bind(&policy.effective_scope)
    .bind(&policy.reason)
    .bind(Utc::now().to_rfc3339())
}
