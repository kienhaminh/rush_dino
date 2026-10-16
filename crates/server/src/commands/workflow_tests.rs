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
fn unknown_child_execution_is_unknown_not_failed() {
    let children = vec![json!({"status": "accepted", "executionState": "unknown"})];
    let (status, _) = classify_script("succeeded", "returned", &children);
    assert!(status == ScriptStatus::Unknown);
}

#[test]
fn failed_children_and_parents_are_failures() {
    for children in [
        vec![json!({"status": "failed", "executionState": null})],
        vec![json!({"status": "accepted", "executionState": "failed"})],
        vec![json!({"status": "accepted", "executionState": "cancelled"})],
    ] {
        let (status, _) = classify_script("succeeded", "returned", &children);
        assert!(status == ScriptStatus::Failed, "{children:?}");
    }
    let (status, _) = classify_script("failed", "threw", &[]);
    assert!(status == ScriptStatus::Failed);
}

#[test]
fn settled_children_and_returned_parent_succeed() {
    let children = vec![json!({"status": "accepted", "executionState": "succeeded"})];
    let (status, error) = classify_script("succeeded", "returned", &children);
    assert!(status == ScriptStatus::Succeeded);
    assert!(error.is_none());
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
async fn cancelling_a_launch_in_flight_is_unknown() {
    let (_home, pool) = binding_pool().await;
    insert_binding(&pool, "task-running", "running").await;
    persist_cancellation(&pool, "task-running").await.unwrap();
    let (state, outcome) = binding_state(&pool, "task-running").await;
    assert_eq!(state, "unknown");
    assert_eq!(outcome["status"], "unknown", "{outcome}");
}

#[tokio::test]
async fn cancelling_a_prepared_binding_is_cancelled() {
    let (_home, pool) = binding_pool().await;
    insert_binding(&pool, "task-prepared", "prepared").await;
    persist_cancellation(&pool, "task-prepared").await.unwrap();
    let (state, outcome) = binding_state(&pool, "task-prepared").await;
    assert_eq!(state, "cancelled");
    assert_eq!(outcome["status"], "cancelled", "{outcome}");
}
