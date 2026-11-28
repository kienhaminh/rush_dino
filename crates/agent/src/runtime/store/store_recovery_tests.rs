use serde_json::json;

#[tokio::test]
async fn only_saved_delegate_frames_preserve_child_runs_during_reconciliation() {
    let (runtime, pool) = crate::runtime::service::AgentRuntime::in_memory().await;
    for (id, source) in [
        ("root", None),
        ("child", Some("tool:delegate")),
        ("unrelated", None),
        ("orphan", Some("tool:delegate")),
    ] {
        sqlx::query("INSERT INTO runtime_runs(id,kind,state,source,title,provider,model,created_at,updated_at) VALUES(?,'assistant','running',?,'test','test','test','2020-01-01T00:00:00Z','2020-01-01T00:00:00Z')")
            .bind(id).bind(source).execute(&*pool).await.unwrap();
    }
    let checkpoint = json!({"react":{
        "calls":[{"arguments":{"child_run_id":"unrelated"}}],
        "children":{"0":{"metadata":{"child_run_id":"child"}}}
    }});
    sqlx::query("INSERT INTO approval_checkpoints(run_id,request_id,checkpoint_json,request_json,state) VALUES('root','approval',?,'{}','pending')")
        .bind(checkpoint.to_string()).execute(&*pool).await.unwrap();
    runtime
        .reconcile_incomplete_runs("2030-01-01T00:00:00Z")
        .await
        .unwrap();
    for (id, expected) in [
        ("root", "running"),
        ("child", "running"),
        ("unrelated", "failed"),
        ("orphan", "failed"),
    ] {
        let actual: String = sqlx::query_scalar("SELECT state FROM runtime_runs WHERE id=?")
            .bind(id)
            .fetch_one(&*pool)
            .await
            .unwrap();
        assert_eq!(actual, expected, "reconciliation for {id}");
    }
}
