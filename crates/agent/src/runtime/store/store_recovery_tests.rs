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

#[tokio::test]
async fn reconcile_incomplete_runs_rolls_back_failed_batch_and_replays_once() {
    let (runtime, pool) = crate::runtime::service::AgentRuntime::in_memory().await;
    sqlx::query("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<503)
 INSERT INTO runtime_runs(id,kind,state,title,provider,model,created_at,updated_at)
 SELECT CAST(i AS TEXT),'assistant',CASE WHEN i=502 THEN 'completed' ELSE 'running' END,'test','test','test', CASE WHEN i=503 THEN '2040' ELSE '2020' END,'2020' FROM n").execute(&*pool).await.unwrap();
    sqlx::query("CREATE TRIGGER reject_event BEFORE INSERT ON runtime_run_events BEGIN SELECT RAISE(ABORT,'injected'); END").execute(&*pool).await.unwrap();
    assert!(runtime.reconcile_incomplete_runs("2030").await.is_err());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM runtime_runs WHERE state='failed'")
            .fetch_one(&*pool)
            .await
            .unwrap(),
        0
    );
    sqlx::query("DROP TRIGGER reject_event")
        .execute(&*pool)
        .await
        .unwrap();
    for _ in 0..2 {
        runtime.reconcile_incomplete_runs("2030").await.unwrap();
    }
    let counts:(i64,i64,i64)=sqlx::query_as("SELECT COUNT(*),COUNT(DISTINCT run_id),SUM(r.state='failed' AND CAST(r.id AS INTEGER)<=501) FROM runtime_run_events e JOIN runtime_runs r ON r.id=e.run_id WHERE e.event_type='reconciled_after_restart'").fetch_one(&*pool).await.unwrap();
    assert_eq!(counts, (501, 501, 501));
}
