//! Workflow script settlement in isolation. Failure modes, written before the code:
//! 1. a required child whose execution state is `unknown` is reported as a
//!    failure, so a retry repeats its side effect;
//! 2. a refused or failed child is reported as anything but a failure;
//! 3. cancellation classifies a binding whose launch is in flight (`running`,
//!    no receipt yet) as safely cancelled;
//! 4. cancellation of a binding that never started reports an unknown effect.
use serde_json::json;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

use super::{classify_script, persist_cancellation, ScriptStatus};

#[test]
fn script_settlement_follows_parent_and_required_children() {
    let accepted = |state: &str| json!({"status": "accepted", "executionState": state});
    let cases = [
        (
            "unknown child is unknown, not failed",
            "succeeded",
            "returned",
            vec![accepted("unknown")],
            ScriptStatus::Unknown,
        ),
        (
            "refused child fails",
            "succeeded",
            "returned",
            vec![json!({"status": "failed", "executionState": null})],
            ScriptStatus::Failed,
        ),
        (
            "failed child fails",
            "succeeded",
            "returned",
            vec![accepted("failed")],
            ScriptStatus::Failed,
        ),
        (
            "cancelled child fails",
            "succeeded",
            "returned",
            vec![accepted("cancelled")],
            ScriptStatus::Failed,
        ),
        (
            "thrown parent fails",
            "failed",
            "threw",
            vec![],
            ScriptStatus::Failed,
        ),
        (
            "settled children and returned parent succeed",
            "succeeded",
            "returned",
            vec![accepted("succeeded")],
            ScriptStatus::Succeeded,
        ),
    ];
    for (case, parent, completion, children, expected) in cases {
        let (status, error) = classify_script(parent, completion, &children);
        assert!(status == expected, "{case}");
        if expected == ScriptStatus::Succeeded {
            assert!(error.is_none(), "{case}");
        }
    }
}

async fn binding_pool() -> (tempfile::TempDir, sqlx::SqlitePool) {
    let home = tempfile::tempdir().unwrap();
    // Only the binding row matters here; its Work/attempt chain is out of scope.
    let options = SqliteConnectOptions::new()
        .filename(home.path().join("work.db"))
        .create_if_missing(true)
        .foreign_keys(false);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    (home, pool)
}

async fn insert_binding(pool: &sqlx::SqlitePool, task_id: &str, state: &str) {
    sqlx::query(
        "INSERT INTO workflow_script_bindings (attempt_id,owner_id,work_id,stage,project_id, \
         task_id,request_id,source,source_sha256,input_json,input_sha256,execution_id,state, \
         created_at,updated_at) VALUES (?,'owner','work','execute','project',?,?,'return 1;', \
         'digest','{}','digest',NULL,?,'2026-10-16','2026-10-16')",
    )
    .bind(format!("attempt-{task_id}"))
    .bind(task_id)
    .bind(format!("request-{task_id}"))
    .bind(state)
    .execute(pool)
    .await
    .unwrap();
}

async fn binding_state(pool: &sqlx::SqlitePool, task_id: &str) -> (String, serde_json::Value) {
    let (state, outcome): (String, String) =
        sqlx::query_as("SELECT state,outcome_json FROM workflow_script_bindings WHERE task_id=?")
            .bind(task_id)
            .fetch_one(pool)
            .await
            .unwrap();
    (state, serde_json::from_str(&outcome).unwrap())
}

#[tokio::test]
async fn cancellation_is_unknown_once_a_launch_may_be_in_flight() {
    let (_home, pool) = binding_pool().await;
    for (case, task_id, before, expected) in [
        ("launch in flight", "task-running", "running", "unknown"),
        ("never started", "task-prepared", "prepared", "cancelled"),
    ] {
        insert_binding(&pool, task_id, before).await;
        persist_cancellation(&pool, task_id).await.unwrap();
        let (state, outcome) = binding_state(&pool, task_id).await;
        assert_eq!(state, expected, "{case}");
        assert_eq!(outcome["status"], expected, "{case}: {outcome}");
    }
}
