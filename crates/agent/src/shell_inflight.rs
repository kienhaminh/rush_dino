//! Shells that have started and not yet recorded a result. A crash leaves the
//! row so the operator sees an unknown outcome instead of a vanished command.
use rushdino_common::models::{Message, Role};
use rushdino_common::Result;
use sqlx::{Row, SqlitePool};
use std::sync::Arc;
use uuid::Uuid;

pub const INTERRUPTED_SHELL: &str =
    "This shell was in flight when RushDino stopped. It was not run again. Check whether it finished.";

pub async fn note_running(
    pool: &SqlitePool,
    id: &str,
    run_id: Option<&str>,
    conversation_id: Option<&str>,
    command: &str,
    cwd: &str,
) -> Result<()> {
    if let Some(mut frame) = crate::approval_checkpoint::current() {
        if frame["active_shell"]["id"].as_str() != Some(id) {
            frame["active_shell"] = serde_json::json!({"id": id});
            crate::approval_checkpoint::update(frame);
            crate::approval_checkpoint::flush().await?;
        }
    }
    sqlx::query(
        "INSERT INTO shell_inflight (id, run_id, conversation_id, command, cwd, state, created_at) VALUES (?, ?, ?, ?, ?, 'running', ?) ON CONFLICT(id) DO NOTHING",
    )
    .bind(id)
    .bind(run_id)
    .bind(conversation_id)
    .bind(command)
    .bind(cwd)
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn note_done(pool: &SqlitePool, id: &str) -> Result<()> {
    sqlx::query("UPDATE shell_inflight SET state='done' WHERE id=? AND state='running'")
        .bind(id)
        .execute(pool)
        .await?;
    if let Some(mut frame) = crate::approval_checkpoint::current() {
        if frame["active_shell"]["id"].as_str() == Some(id) {
            frame
                .as_object_mut()
                .expect("shell frame")
                .remove("active_shell");
            crate::approval_checkpoint::update(frame);
        }
    }
    Ok(())
}

/// Marks every shell that was still running as unknown and tells the operator.
pub async fn surface_unknown(pool: Arc<SqlitePool>) -> Result<()> {
    let rows = sqlx::query(
        "SELECT id, run_id, conversation_id, command FROM shell_inflight s WHERE state='running' AND NOT EXISTS(SELECT 1 FROM durable_shells d WHERE d.id=s.id)",
    )
    .fetch_all(&*pool)
    .await?;
    for row in rows {
        let id: String = row.get("id");
        let command: String = row.get("command");
        let body = format!("{INTERRUPTED_SHELL}\n\n`{command}`");
        sqlx::query("UPDATE shell_inflight SET state='unknown' WHERE id=? AND state='running'")
            .bind(&id)
            .execute(&*pool)
            .await?;
        if let Some(conversation_id) = row.get::<Option<String>, _>("conversation_id") {
            let message =
                Message::new(format!("shell-unknown-{id}"), Role::Assistant, body.clone());
            let conversation = crate::conversation::ConversationManager::new(pool.clone());
            if conversation
                .save_message(&conversation_id, &message)
                .await
                .is_err()
            {
                tracing::warn!(%conversation_id, "could not surface an interrupted shell");
            }
        }
        if let Some(run_id) = row.get::<Option<String>, _>("run_id") {
            sqlx::query(
                "UPDATE runtime_runs SET error=?, reason=? WHERE id=? AND state IN ('running','failed') AND COALESCE(error,'') NOT LIKE '%outcome is unknown%'",
            )
            .bind(&body)
            .bind(&body)
            .bind(&run_id)
            .execute(&*pool)
            .await?;
            sqlx::query(
                "UPDATE trace_spans SET status='error', output_excerpt=? WHERE status='running' AND name IN ('bash','shell') AND trace_id IN (SELECT trace_id FROM runtime_runs WHERE id=? AND trace_id IS NOT NULL)",
            )
            .bind(&body)
            .bind(&run_id)
            .execute(&*pool)
            .await?;
        }
    }
    Ok(())
}

pub fn new_id() -> String {
    crate::approval_checkpoint::current()
        .and_then(|frame| frame["active_shell"]["id"].as_str().map(str::to_owned))
        .unwrap_or_else(|| Uuid::new_v4().to_string())
}

#[cfg(test)]
#[path = "shell_inflight_tests.rs"]
mod tests;
