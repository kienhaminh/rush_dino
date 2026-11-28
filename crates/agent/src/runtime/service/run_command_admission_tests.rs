use std::sync::Arc;

use serde_json::json;

use crate::runtime::AgentRuntime;

#[tokio::test]
async fn concurrent_reservation_and_restart_never_readmit_an_uncertain_request() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("runs.db");
    let pool = Arc::new(rushdino_common::test_db::file_pool(&path).await.unwrap());
    let first = AgentRuntime::new(pool.clone());
    let second = AgentRuntime::new(pool.clone());
    let (a, b) = tokio::join!(
        first.reserve_run_command("owner", "request", "payload-a"),
        second.reserve_run_command("owner", "request", "payload-a"),
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_ne!(a.is_reserved(), b.is_reserved());
    assert!(a.receipt().is_none() && b.receipt().is_none());
    assert!(matches!(
        first
            .reserve_run_command("owner", "request", "payload-b")
            .await,
        Err(rushdino_common::AppError::Conflict(code)) if code == "request_content_conflict"
    ));
    assert!(first
        .reserve_run_command("another-owner", "request", "payload-b")
        .await
        .unwrap()
        .is_reserved());
    drop((first, second));
    pool.close().await;
    let reopened = Arc::new(rushdino_common::test_db::file_pool(&path).await.unwrap());
    let runtime = AgentRuntime::new(reopened);
    let pending = runtime
        .reserve_run_command("owner", "request", "payload-a")
        .await
        .unwrap();
    assert!(!pending.is_reserved());
    assert!(pending.receipt().is_none());
}

#[tokio::test]
async fn admission_receipt_is_immutable_and_survives_run_deletion() {
    let (runtime, pool) = AgentRuntime::in_memory().await;
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,title,provider,model,created_at,updated_at) VALUES('run-a','assistant','queued','test','test','test','2026-01-01','2026-01-01')")
        .execute(pool.as_ref())
        .await
        .unwrap();
    assert!(runtime
        .reserve_run_command("owner", "request", "digest")
        .await
        .unwrap()
        .is_reserved());
    let admission = json!({"run": {
        "id": "run-a", "state": "queued", "outcome": "pending", "error": null
    }});
    runtime
        .complete_run_command("owner", "request", "digest", "run-a", &admission)
        .await
        .unwrap();
    let changed = json!({"run": {
        "id": "run-b", "state": "completed", "outcome": "success", "error": null
    }});
    assert!(runtime
        .complete_run_command("owner", "request", "digest", "run-b", &changed)
        .await
        .is_err());
    sqlx::query("DELETE FROM runtime_runs WHERE id='run-a'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let replay = runtime
        .lookup_run_command("owner", "request", "digest")
        .await
        .unwrap()
        .unwrap();
    assert!(!replay.is_reserved());
    assert_eq!(replay.receipt(), Some(&admission));
    assert!(matches!(
        runtime
            .lookup_run_command("owner", "request", "other-project-digest")
            .await,
        Err(rushdino_common::AppError::Conflict(code)) if code == "request_content_conflict"
    ));
}
