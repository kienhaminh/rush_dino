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
            target: CronTargetInput::WorkflowRun {
                workflow_id: "template-work".to_owned(),
                input: None,
            },
            enabled: Some(true),
            timezone: Some("UTC".to_owned()),
            reentrant: Some(false),
        })
        .await
        .expect("create job");
    sqlx::query("UPDATE cron_jobs SET state='running' WHERE id=?")
        .bind(&job.id)
        .execute(manager.pool.as_ref())
        .await
        .expect("simulate scheduler claim before run receipt is inserted");

    let now = Utc::now();
    let manual = manager
        .begin_run(&job.id, "manual", now)
        .await
        .expect_err("manual run must not overlap an in-flight scheduler claim");
    assert!(manual.to_string().contains("already running or claimed"));

    let run_id = manager
        .begin_run(&job.id, "schedule", now)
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
