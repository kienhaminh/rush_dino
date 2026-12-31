use super::*;
use sqlx::sqlite::SqlitePoolOptions;

async fn fixture(detector: &str, status: &str) -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::query("CREATE TABLE dream_issues (id TEXT, agent_id TEXT, detector TEXT, signature TEXT, model TEXT, cohort TEXT, status TEXT, priority INTEGER, applied_at TEXT, updated_at TEXT, change_id TEXT)").execute(&pool).await.unwrap();
    sqlx::query("CREATE TABLE dream_tasks (task_id TEXT,agent_id TEXT,model TEXT,cohort TEXT,started_at TEXT,ended_at TEXT,status TEXT,total_tokens INTEGER,cost_micro_usd INTEGER,duration_ms INTEGER,feedback TEXT,trace_ids TEXT)").execute(&pool).await.unwrap();
    sqlx::query("CREATE TABLE dream_task_signals (task_id TEXT,detector TEXT,signature TEXT)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO dream_issues VALUES ('i','bot',?1,'sig','model','cohort',?2,2,'2026-06-01T00:00:00Z','2026-06-01T00:00:00Z',NULL)").bind(detector).bind(status).execute(&pool).await.unwrap();
    pool
}
async fn task(
    pool: &SqlitePool,
    id: &str,
    date: &str,
    feedback: &str,
    signal: bool,
    detector: &str,
) {
    sqlx::query(
        "INSERT INTO dream_tasks VALUES (?1,'bot','model','cohort',?2,?2,'failed',100,NULL,200,?3,json_array(?1))",
    )
    .bind(id)
    .bind(date)
    .bind(feedback)
    .execute(pool)
    .await
    .unwrap();
    if signal {
        sqlx::query("INSERT INTO dream_task_signals VALUES (?1,?2,'sig')")
            .bind(id)
            .bind(detector)
            .execute(pool)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn compares_work_before_and_after_unless_a_retired_change_is_linked() {
    let pool = fixture("tool_failure", "measuring").await;
    for id in ["before", "before_too"] {
        task(&pool, id, "2026-05-01", "follow_up", true, "tool_failure").await;
    }
    task(
        &pool,
        "after",
        "2026-07-01",
        "follow_up",
        false,
        "tool_failure",
    )
    .await;
    let (before, after) = samples(&pool, "i").await.unwrap();
    assert_eq!((before.tasks, after.tasks), (1, 1));
    assert_eq!(
        (before.signal_rate, after.signal_rate),
        (Some(1.0), Some(0.0))
    );

    sqlx::query("UPDATE dream_issues SET change_id='c'")
        .execute(&pool)
        .await
        .unwrap();
    let (before, after) = samples(&pool, "i").await.unwrap();
    assert_eq!((before.tasks, after.tasks), (0, 0));
}
