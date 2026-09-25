use sqlx::{Row, SqlitePool};

async fn legacy_pool(status: &str) -> SqlitePool {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::raw_sql("CREATE TABLE workflows(id TEXT PRIMARY KEY); CREATE TABLE workflow_steps(id TEXT); CREATE TABLE workflow_runs(id TEXT,status TEXT); CREATE TABLE workflow_run_steps(id TEXT,status TEXT); CREATE TABLE cron_jobs(id TEXT,target_kind TEXT,state TEXT,enabled INTEGER,next_run_at TEXT,updated_at TEXT); CREATE TABLE cron_job_runs(id TEXT,workflow_run_id TEXT); INSERT INTO workflows VALUES('legacy'); INSERT INTO cron_jobs VALUES('cron','workflow_run','active',1,'future','old');").execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO workflow_runs VALUES('run',?)")
        .bind(status)
        .execute(&pool)
        .await
        .unwrap();
    pool
}

#[tokio::test]
async fn completed_history_is_archived_and_old_schedules_cannot_dispatch() {
    let pool = legacy_pool("succeeded").await;
    sqlx::raw_sql(include_str!(
        "../migrations/024_archive_workflow_runner.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();
    let status: String =
        sqlx::query_scalar("SELECT status FROM archived_workflow_runs WHERE id='run'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status, "succeeded");
    let cron =
        sqlx::query("SELECT state,enabled,next_run_at,work_id FROM cron_jobs WHERE id='cron'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(cron.get::<String, _>("state"), "paused");
    assert_eq!(cron.get::<i64, _>("enabled"), 0);
    assert!(cron.get::<Option<String>, _>("next_run_at").is_none());
    assert!(cron.get::<Option<String>, _>("work_id").is_none());
}

#[tokio::test]
async fn unresolved_legacy_run_must_be_drained_before_archiving() {
    for status in ["running", "queued", "unknown"] {
        let pool = legacy_pool(status).await;
        let result = sqlx::raw_sql(include_str!(
            "../migrations/024_archive_workflow_runner.sql"
        ))
        .execute(&pool)
        .await;
        assert!(result.is_err());
        let preserved: String =
            sqlx::query_scalar("SELECT status FROM workflow_runs WHERE id='run'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(preserved, status);
    }
}
