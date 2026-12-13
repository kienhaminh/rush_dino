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
    sqlx::query("CREATE TABLE dream_changes(id TEXT,operation TEXT,record_id TEXT)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("CREATE TABLE derived_records(id TEXT,kind TEXT)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("CREATE TABLE derived_record_versions(record_id TEXT,version INTEGER,text TEXT,change_id TEXT)").execute(&pool).await.unwrap();
    sqlx::query("CREATE TABLE dream_exposures(trace_id TEXT,agent_id TEXT,kind TEXT,subject TEXT,version TEXT)").execute(&pool).await.unwrap();
    sqlx::query("CREATE TABLE dream_skill_proposals(id TEXT,applied_at TEXT)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("CREATE TABLE dream_skill_versions(proposal_id TEXT,skill TEXT,before_hash TEXT,after_hash TEXT)").execute(&pool).await.unwrap();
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

async fn expose(
    pool: &SqlitePool,
    trace: &str,
    actor: &str,
    kind: &str,
    subject: &str,
    version: &str,
) {
    sqlx::query("INSERT INTO dream_exposures VALUES(?1,?2,?3,?4,?5)")
        .bind(trace)
        .bind(actor)
        .bind(kind)
        .bind(subject)
        .bind(version)
        .execute(pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn guidance_edit_requires_exact_versions_and_excludes_mixed_exposures() {
    let pool = fixture("tool_failure", "measuring").await;
    sqlx::query("UPDATE dream_issues SET change_id='c'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO dream_changes VALUES('c','rephrase','g')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO derived_records VALUES('g','guidance')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO derived_record_versions VALUES('g',1,'old wording','prior'),('g',2,'new wording','c')").execute(&pool).await.unwrap();
    let old = rushdino_common::digest::sha256_hex(b"old wording");
    let new = rushdino_common::digest::sha256_hex(b"new wording");
    for id in ["before", "before_missing", "before_mixed"] {
        task(&pool, id, "2026-05-01", "follow_up", true, "tool_failure").await;
    }
    for id in ["after", "after_wrong_actor", "after_mixed"] {
        task(&pool, id, "2026-07-01", "follow_up", false, "tool_failure").await;
    }
    for id in ["before", "before_mixed"] {
        expose(&pool, id, "bot", "guidance", "g", &old).await;
    }
    for id in ["after", "after_mixed"] {
        expose(&pool, id, "bot", "guidance", "g", &new).await;
    }
    expose(&pool, "before_mixed", "bot", "guidance", "g", &new).await;
    expose(&pool, "after_mixed", "bot", "guidance", "g", &old).await;
    expose(&pool, "after_wrong_actor", "other", "guidance", "g", &new).await;
    let (before, after) = samples(&pool, "i").await.unwrap();
    assert_eq!(
        (
            before.tasks,
            after.tasks,
            before.signal_rate,
            after.signal_rate
        ),
        (1, 1, Some(1.0), Some(0.0))
    );
    sqlx::query("DELETE FROM derived_record_versions WHERE version=1")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(samples(&pool, "i").await.unwrap().0.tasks, 0);
}

#[tokio::test]
async fn new_guidance_compares_an_unexposed_baseline_to_exposed_work() {
    let pool = fixture("tool_failure", "measuring").await;
    sqlx::query("UPDATE dream_issues SET change_id='c'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO dream_changes VALUES('c','add','g')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO derived_records VALUES('g','guidance')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO derived_record_versions VALUES('g',1,'new wording','c')")
        .execute(&pool)
        .await
        .unwrap();
    for id in ["before", "before_exposed"] {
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
    let hash = rushdino_common::digest::sha256_hex(b"new wording");
    expose(&pool, "before_exposed", "bot", "guidance", "g", &hash).await;
    expose(&pool, "after", "bot", "guidance", "g", &hash).await;
    let (before, after) = samples(&pool, "i").await.unwrap();
    assert_eq!((before.tasks, after.tasks), (1, 1));
}

#[tokio::test]
async fn skill_pairs_exposed_known_feedback_within_matching_cohorts() {
    let pool = fixture("tool_failure", "measuring").await;
    sqlx::query("INSERT INTO dream_skill_proposals VALUES('p','2026-06-01')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO dream_skill_versions VALUES('p','writing','old','new')")
        .execute(&pool)
        .await
        .unwrap();
    for id in [
        "before",
        "before_mixed",
        "before_unknown",
        "before_other_cohort",
    ] {
        task(&pool, id, "2026-05-01", "follow_up", false, "tool_failure").await;
        expose(&pool, id, "bot", "skill", "writing", "old").await;
    }
    for id in ["after", "after_mixed", "after_wrong_actor"] {
        task(&pool, id, "2026-07-01", "follow_up", false, "tool_failure").await;
    }
    expose(&pool, "after", "bot", "skill", "writing", "new").await;
    expose(&pool, "after_mixed", "bot", "skill", "writing", "new").await;
    expose(&pool, "after_mixed", "bot", "skill", "writing", "old").await;
    expose(&pool, "before_mixed", "bot", "skill", "writing", "new").await;
    expose(
        &pool,
        "after_wrong_actor",
        "other",
        "skill",
        "writing",
        "new",
    )
    .await;
    sqlx::query("UPDATE dream_tasks SET feedback='unknown' WHERE task_id='before_unknown'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE dream_tasks SET cohort='other' WHERE task_id='before_other_cohort'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE dream_tasks SET status='completed' WHERE task_id='after'")
        .execute(&pool)
        .await
        .unwrap();
    let (before, after, bids, aids) = skill_samples(&pool, "p").await.unwrap();
    assert_eq!(
        (bids, aids),
        (vec!["before".to_string()], vec!["after".to_string()])
    );
    assert_eq!(
        (before.signal_rate, after.signal_rate),
        (Some(1.0), Some(0.0))
    );
}
#[tokio::test]
async fn objective_signals_can_improve_without_feedback_but_unknown_cost_stays_unknown() {
    let pool = fixture("tool_failure", "measuring").await;
    for n in 0..5 {
        task(
            &pool,
            &format!("b{n}"),
            "2026-05-01T00:00:00Z",
            "unknown",
            true,
            "tool_failure",
        )
        .await;
        task(
            &pool,
            &format!("a{n}"),
            "2026-07-01T00:00:00Z",
            "unknown",
            false,
            "tool_failure",
        )
        .await;
    }
    refresh(&pool).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT status FROM dream_issues")
            .fetch_one(&pool)
            .await
            .unwrap(),
        "improved"
    );
    let (before, after) = samples(&pool, "i").await.unwrap();
    assert_eq!((before.tasks, after.tasks), (5, 5));
    assert_eq!(before.cost_usd, None);
    assert_eq!(after.correction_rate, None);
}
#[tokio::test]
async fn correction_silence_is_not_improvement_and_regression_reopens() {
    let pool = fixture("correction", "measuring").await;
    for n in 0..5 {
        task(
            &pool,
            &format!("b{n}"),
            "2026-05-01T00:00:00Z",
            "correction",
            true,
            "correction",
        )
        .await;
        task(
            &pool,
            &format!("a{n}"),
            "2026-07-01T00:00:00Z",
            "unknown",
            false,
            "correction",
        )
        .await;
    }
    refresh(&pool).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT status FROM dream_issues")
            .fetch_one(&pool)
            .await
            .unwrap(),
        "measuring"
    );
    assert_eq!(samples(&pool, "i").await.unwrap().1.signal_rate, None);
    sqlx::query("UPDATE dream_tasks SET feedback=CASE WHEN task_id LIKE 'b%' THEN 'follow_up' ELSE 'correction' END").execute(&pool).await.unwrap();
    refresh(&pool).await.unwrap();
    let row: (String, i64) = sqlx::query_as("SELECT status,priority FROM dream_issues")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(row, ("reopened".into(), 0));
}

#[tokio::test]
async fn mixed_feedback_reports_its_own_denominator_and_waits_for_support() {
    let pool = fixture("correction", "measuring").await;
    for n in 0..7 {
        task(
            &pool,
            &format!("b{n}"),
            "2026-05-01",
            if n < 5 { "correction" } else { "unknown" },
            true,
            "correction",
        )
        .await;
        task(
            &pool,
            &format!("a{n}"),
            "2026-07-01",
            if n < 4 { "follow_up" } else { "unknown" },
            false,
            "correction",
        )
        .await;
    }
    let (before, after) = samples(&pool, "i").await.unwrap();
    assert_eq!(
        (before.tasks, before.feedback_tasks, before.correction_rate),
        (7, 5, Some(1.0))
    );
    assert_eq!(
        (after.tasks, after.feedback_tasks, after.correction_rate),
        (7, 4, Some(0.0))
    );
    refresh(&pool).await.unwrap();
    let status =
        || sqlx::query_scalar::<_, String>("SELECT status FROM dream_issues").fetch_one(&pool);
    assert_eq!(status().await.unwrap(), "measuring");
    sqlx::query("UPDATE dream_tasks SET feedback='follow_up' WHERE task_id='a4'")
        .execute(&pool)
        .await
        .unwrap();
    refresh(&pool).await.unwrap();
    assert_eq!(status().await.unwrap(), "improved");
    sqlx::query("UPDATE dream_tasks SET feedback='correction' WHERE task_id LIKE 'a%'")
        .execute(&pool)
        .await
        .unwrap();
    refresh(&pool).await.unwrap();
    assert_eq!(status().await.unwrap(), "measuring");
}
