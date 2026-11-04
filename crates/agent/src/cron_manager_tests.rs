use super::*;

async fn setup_manager() -> CronManager {
    let pool = SqlitePool::connect(":memory:").await.expect("memory db");
    rushdino_common::db::run_migrations(&pool)
        .await
        .expect("run migrations");
    CronManager::new(Arc::new(pool))
}

#[tokio::test]
async fn scheduler_claim_blocks_manual_nonreentrant_run_before_receipt_insert() {
    let manager = setup_manager().await;
    let job = manager
        .create_job(CreateCronJobInput {
            name: "claimed-work".to_owned(),
            description: String::new(),
            schedule: CronScheduleInput::Every {
                interval_seconds: 300,
            },
            target: CronTargetInput::Task {
                project_id: "project".to_owned(),
                title: "Claimed task".to_owned(),
                request: "Do the work".to_owned(),
                criteria: vec!["Work is complete".to_owned()],
                workflow_id: "template-work".to_owned(),
            },
            enabled: Some(true),
            timezone: Some("UTC".to_owned()),
            reentrant: Some(false),
        })
        .await
        .expect("create job");
    let now = Utc::now() + Duration::seconds(301);
    let claims = manager.claim_due_jobs(1, now).await.expect("claim due job");
    assert_eq!(claims.len(), 1);
    let token = claims[0].claim_token.as_deref().expect("claim token");
    let manual = manager
        .begin_run(&job.id, "manual", now)
        .await
        .expect_err("manual run must not overlap an in-flight scheduler claim");
    assert!(manual.to_string().contains("already running or claimed"));
    assert!(manager.list_runs(&job.id, 10).await.unwrap().is_empty());

    let stale_token = format!("{token}-stale");
    let stale = manager
        .begin_run_expected(&job.id, "schedule", now, None, Some(&stale_token))
        .await
        .expect_err("a stale claim cannot start a run");
    assert!(stale.to_string().contains("claim is no longer current"));
    assert!(manager.list_runs(&job.id, 10).await.unwrap().is_empty());

    let run_id = manager
        .begin_run_expected(&job.id, "schedule", now, None, Some(token))
        .await
        .expect("scheduler should be allowed to consume its own claim");
    let runs = manager.list_runs(&job.id, 10).await.expect("list runs");
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].id, run_id);
    assert_eq!(runs[0].status, CronRunStatus::Running);

    sqlx::query("UPDATE cron_jobs SET reentrant=1 WHERE id=?")
        .bind(&job.id)
        .execute(manager.pool.as_ref())
        .await
        .unwrap();
    manager
        .begin_run(&job.id, "manual", now)
        .await
        .expect("explicitly reentrant jobs permit overlapping runs");
    assert_eq!(manager.list_runs(&job.id, 10).await.unwrap().len(), 2);
}
