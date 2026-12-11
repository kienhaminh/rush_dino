#[tokio::test]
async fn reconcile_incomplete_runs_marks_stale_runs_failed() {
    let (runtime, pool) = crate::runtime::service::AgentRuntime::in_memory().await;
    sqlx::query(
        "INSERT INTO runtime_runs(id,kind,state,source,title,provider,model,created_at,updated_at) \
         VALUES('stale','assistant','running',NULL,'test','test','test','2020-01-01T00:00:00Z','2020-01-01T00:00:00Z')",
    )
    .execute(&*pool)
    .await
    .unwrap();
    runtime
        .reconcile_incomplete_runs("2030-01-01T00:00:00Z")
        .await
        .unwrap();
    let actual: String = sqlx::query_scalar("SELECT state FROM runtime_runs WHERE id='stale'")
        .fetch_one(&*pool)
        .await
        .unwrap();
    assert_eq!(actual, "failed");
}
