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

#[tokio::test]
async fn a_detached_shell_receipt_is_resumed_instead_of_surfaced_unknown() {
    let (_runtime, pool) = crate::runtime::AgentRuntime::in_memory().await;
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,title,provider,model,created_at,updated_at) VALUES('run','assistant','running','shell','test','test','now','now')")
        .execute(&*pool).await.unwrap();
    crate::approval_checkpoint::scope(serde_json::json!({"run_id": "run", "resume_request": {}, "react": {"started": {"0": true}}}), crate::approval_checkpoint::bind_pool(pool.clone(), async {
        // An answered approval without a launch claim can still be consumed.
        assert!(crate::approval_checkpoint::resume_tool("bash", "0").await);
        note_running(&pool, "shell", Some("run"), Some("desktop"), "echo once", "/tmp").await.unwrap();
        sqlx::query("INSERT INTO durable_shells(id,run_id,caller_json,token_digest,spec_json,checkpoint_json,state,result_json,heartbeat) VALUES('shell','run','{}',X'00',?,'{}','running',?,0)")
            .bind(r#"{"command":"echo once","cwd":"/tmp","fence":null,"timeout":30}"#)
            .bind(r#"{"status":"0","stdout":"once","stderr":""}"#)
            .execute(&*pool).await.unwrap();
        surface_unknown(pool.clone()).await.unwrap();
        assert!(crate::approval_checkpoint::resume_tool("bash", "0").await);
        sqlx::query("UPDATE durable_shells SET state='done' WHERE id='shell'").execute(&*pool).await.unwrap();
        surface_unknown(pool.clone()).await.unwrap();
        let result = crate::durable_shell::DurableShellStore::wait(pool.clone(), "shell").await.unwrap();
        assert_eq!(result.stdout, "once");
    })).await;
    let messages: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE conversation_id='desktop'")
            .fetch_one(&*pool)
            .await
            .unwrap();
    assert_eq!(
        messages, 0,
        "a durable result must not be reported as unknown"
    );
}
