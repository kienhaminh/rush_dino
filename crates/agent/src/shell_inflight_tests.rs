use std::sync::Arc;

use super::{note_running, surface_unknown, INTERRUPTED_SHELL};

#[tokio::test]
async fn a_shell_in_flight_at_restart_is_unknown_and_not_run_again() {
    let (runtime, pool) = crate::runtime::AgentRuntime::in_memory().await;
    let _runtime = runtime;
    sqlx::query(
        "INSERT INTO runtime_runs(id,kind,state,title,provider,model,created_at,updated_at) VALUES('run','assistant','running','shell','test','test','now','now')",
    )
    .execute(&*pool)
    .await
    .unwrap();
    note_running(
        &pool,
        "shell-1",
        Some("run"),
        Some("desktop"),
        "echo once",
        "/tmp",
    )
    .await
    .unwrap();

    surface_unknown(Arc::clone(&pool)).await.unwrap();
    surface_unknown(Arc::clone(&pool)).await.unwrap();

    let state: String = sqlx::query_scalar("SELECT state FROM shell_inflight WHERE id='shell-1'")
        .fetch_one(&*pool)
        .await
        .unwrap();
    assert_eq!(state, "unknown");
    let messages: Vec<String> = sqlx::query_scalar(
        "SELECT content FROM messages WHERE conversation_id='desktop' AND role='assistant'",
    )
    .fetch_all(&*pool)
    .await
    .unwrap();
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].contains(INTERRUPTED_SHELL), "{messages:?}");
    assert!(messages[0].contains("echo once"), "{messages:?}");
    assert!(!messages[0].contains("Continuing"), "{messages:?}");
}
