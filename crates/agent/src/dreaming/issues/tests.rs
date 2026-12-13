use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

use super::{
    evidence::{Check, Issue},
    queue, Investigator,
};
use crate::{
    background_model::BackgroundChoice,
    dreaming::{judge::DreamJudge, routing::DreamRoutes, runs},
};
use axum::{routing::post, Json, Router};
use rushdino_providers::{CompletionsProvider, Provider};
use serde_json::{json, Value};
use sqlx::SqlitePool;

async fn task(pool: &SqlitePool, id: &str, events: i64) {
    sqlx::query("INSERT INTO dream_tasks(task_id,agent_id,started_at,ended_at,status,model,cohort,
        trace_ids,observation_ids) VALUES(?1,(SELECT id FROM bots WHERE is_main=1),'2026-12-01','2026-12-02','completed','test','files',
        json_array(?1),json_array('evidence'))")
        .bind(id).execute(pool).await.unwrap();
    if events > 0 {
        sqlx::query("INSERT INTO dream_task_signals(task_id,detector,signature,occurrences) VALUES(?1,'repeated_read','key',?2)")
            .bind(id).bind(events).execute(pool).await.unwrap();
    }
}

async fn fixture() -> Arc<SqlitePool> {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    sqlx::query("INSERT INTO observations(id,source_id,provenance,kind,content,evidence_json,created_at)
           VALUES ('evidence','src','system','trace','The read tool failed.',json_object('conversationId','desktop','agentId',(SELECT id FROM bots WHERE is_main=1)),'2026-12-02')")
        .execute(&*pool).await.unwrap();
    task(&pool, "first", 20).await;
    queue::prioritize(&pool).await.unwrap();
    pool
}

async fn issue(pool: &SqlitePool) -> Issue {
    sqlx::query_as("SELECT * FROM dream_issues WHERE detector='repeated_read'")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn retries_are_one_incident_and_reviews_only_reopen_with_new_support() {
    let pool = fixture().await;
    let first = issue(&pool).await;
    assert_eq!((first.tasks, first.occurrences, first.priority), (1, 20, 3));
    sqlx::query("UPDATE dream_issues SET status='dismissed',reviewed_tasks=tasks")
        .execute(&*pool)
        .await
        .unwrap();
    task(&pool, "second", 2).await;
    queue::prioritize(&pool).await.unwrap();
    assert!(!queue::pending(&pool).await.unwrap());
    task(&pool, "third", 3).await;
    queue::prioritize(&pool).await.unwrap();
    queue::prioritize(&pool).await.unwrap();
    let updated = issue(&pool).await;
    assert!(queue::pending(&pool).await.unwrap());
    assert_eq!(updated.id, first.id);
    assert_eq!(
        (updated.tasks, updated.occurrences, updated.priority),
        (3, 25, 1)
    );
    let brief = updated.brief(&pool).await.unwrap();
    assert_eq!(brief.sources, ["evidence"]);
    for check in [
        Check::InspectTask,
        Check::InspectTrace,
        Check::FindSimilarTasks,
        Check::CompareOutcomes,
        Check::InspectGuidance,
        Check::InspectLearningHistory,
        Check::FindRelatedIssues,
        Check::ValidateHypothesis,
    ] {
        let data = updated.check(&pool, &brief, check).await.unwrap();
        assert!(data.is_array());
    }
}

#[tokio::test]
async fn application_starts_measurement_and_a_reverted_change_is_top_priority() {
    let pool = fixture().await;
    let dream = runs::begin(&pool).await.unwrap();
    sqlx::query("INSERT INTO dream_changes(id,dream_id,operation,status,created_at) VALUES('c',?1,'add','proposed','2026-12-03')").bind(dream.id).execute(&*pool).await.unwrap();
    sqlx::query("UPDATE dream_issues SET status='investigated',change_id='c'")
        .execute(&*pool)
        .await
        .unwrap();
    queue::sync_changes(&pool).await.unwrap();
    let status = || {
        sqlx::query_as::<_, (String, Option<String>)>("SELECT status,applied_at FROM dream_issues")
            .fetch_one(&*pool)
    };
    assert_eq!(status().await.unwrap(), ("investigated".into(), None));
    sqlx::query("UPDATE dream_changes SET status='applied',decided_at='2026-12-04'")
        .execute(&*pool)
        .await
        .unwrap();
    queue::sync_changes(&pool).await.unwrap();
    assert_eq!(
        status().await.unwrap(),
        ("measuring".into(), Some("2026-12-04".into()))
    );
    sqlx::query("UPDATE dream_changes SET undone_at='2026-12-05'")
        .execute(&*pool)
        .await
        .unwrap();
    queue::sync_changes(&pool).await.unwrap();
    assert_eq!(status().await.unwrap().0, "reopened");
    assert_eq!(issue(&pool).await.priority, 0);
}

async fn scripted(pool: &Arc<SqlitePool>, replies: Vec<Value>, budget: u64) -> Vec<Value> {
    run_script(pool, replies, budget, false).await
}

async fn run_script(
    pool: &Arc<SqlitePool>,
    replies: Vec<Value>,
    budget: u64,
    consolidate: bool,
) -> Vec<Value> {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let capture = calls.clone();
    let messages = Arc::new(Mutex::new(VecDeque::from(replies)));
    let app=Router::new().route("/chat/completions",post(move |Json(input):Json<Value>| {
        capture.lock().unwrap().push(input);
        let response=messages.lock().unwrap().pop_front().unwrap_or(Value::Null);
        async move{
            let chunk=json!({"choices":[{"index":0,"delta":{"content":response.to_string()},"finish_reason":"stop"}]});
            format!("data: {chunk}\n\ndata: [DONE]\n\n")
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let choice = BackgroundChoice {
        provider: Arc::new(Provider::OpenRouter(CompletionsProvider::new(
            format!("http://{addr}"),
            "test".into(),
            Some("dummy".into()),
            Some("openrouter".into()),
        ))),
        provider_name: "openrouter".into(),
        profile_id: None,
        model: "test".into(),
    };
    let judge = DreamJudge::new(None, None, &choice.provider, "test");
    let main = rushdino_common::bot_identity::main_id(pool).await.unwrap();
    let routes = DreamRoutes::single_for_test(&main, &choice, judge);
    let dream = runs::begin(pool).await.unwrap();
    let reviewer = Investigator {
        pool,
        routes: &routes,
        dream: &dream.id,
        budget,
        max_items: 10,
    };
    reviewer.run().await.unwrap();
    reviewer.run().await.unwrap();
    if consolidate {
        crate::dreaming::consolidate::Consolidator {
            pool,
            routes: &routes,
            scope_bot: &main,
            base_prompt: "",
            dream_id: &dream.id,
            max_operations: 10,
            token_budget: budget,
            pin_max_chars: 1000,
            idle_commit_cooldown_minutes: 0,
            calibration_tripped: false,
        }
        .run(0)
        .await
        .unwrap();
    }
    server.abort();
    runs::finish(pool, &dream.id, runs::DreamStatus::Completed, None)
        .await
        .unwrap();
    let requests = calls.lock().unwrap().clone();
    if !requests.is_empty() {
        assert!(runs::spent(pool, &dream.id).await.unwrap() > 0);
    }
    requests
}

#[tokio::test]
async fn priority_evidence_is_proposed_once_even_with_an_ordinary_retry_and_fresh_checkpoint() {
    let pool = fixture().await;
    sqlx::query(
        "INSERT INTO dream_judge_retries(stage,item_key,payload,last_dream)
        VALUES('consolidate_batch','ordinary',?1,'previous')",
    )
    .bind(json!({"owner":rushdino_common::bot_identity::main_id(&pool).await.unwrap(),"ids":["evidence"]}).to_string())
    .execute(&*pool)
    .await
    .unwrap();
    let requests = run_script(&pool, vec![
        json!({"verdict":"guidance","finding":"Repeated reads.","action":"Review reads.","sources":["e1"]}),
        json!({"operations":[]})
    ], 50000, true).await;
    assert_eq!(requests.len(), 2);
    assert!(requests[1]
        .to_string()
        .contains("working practice for repeated_read"));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM dream_judge_retries")
            .fetch_one(&*pool)
            .await
            .unwrap(),
        0
    );
    assert!(runs::checkpoint(&pool).await.unwrap().observation_sequence > 0);
}

#[tokio::test]
async fn review_uses_bounded_checks_and_only_queues_real_evidence() {
    let pool = fixture().await;
    let requests=scripted(&pool,vec![json!({"check":"inspect_task"}),json!({"check":"validate_hypothesis"}),
        json!({"verdict":"guidance","finding":"Repeated reads were observed.","action":"Review repeated reads.","sources":["e1"]})],50000).await;
    assert_eq!(requests.len(), 3);
    assert!(requests[2].to_string().contains("mean_tokens"));
    assert!(!requests[0].to_string().contains("first"));
    let payload: String = sqlx::query_scalar(
        "SELECT payload FROM dream_judge_retries WHERE stage='consolidate_batch'",
    )
    .fetch_one(&*pool)
    .await
    .unwrap();
    let batch: Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(batch["ids"], json!(["evidence"]));
    assert_eq!(
        batch["owner"],
        rushdino_common::bot_identity::main_id(&pool).await.unwrap()
    );
    assert_eq!(batch["issue"], issue(&pool).await.id);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM dream_changes")
            .fetch_one(&*pool)
            .await
            .unwrap(),
        0
    );
    assert!(!queue::pending(&pool).await.unwrap());
}

#[tokio::test]
async fn budget_and_invalid_citations_cannot_publish_changes() {
    let pool = fixture().await;
    assert!(scripted(&pool, vec![], 100).await.is_empty());
    assert!(queue::pending(&pool).await.unwrap());
    let requests = scripted(
        &pool,
        vec![json!({"verdict":"guidance","finding":"Guess","action":"Inspect","sources":["e7"]})],
        50000,
    )
    .await;
    assert_eq!(requests.len(), 1);
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT verdict FROM dream_reviews")
            .fetch_one(&*pool)
            .await
            .unwrap(),
        "deferred"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM dream_priority_sources")
            .fetch_one(&*pool)
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn duplicate_check_stops_investigation_without_a_third_call() {
    let pool = fixture().await;
    let requests = scripted(&pool, vec![json!({"check":"inspect_task"}); 4], 50000).await;
    assert_eq!(requests.len(), 2);
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT status FROM dream_issues")
            .fetch_one(&*pool)
            .await
            .unwrap(),
        "watching"
    );
}

#[tokio::test]
async fn a_full_queue_reviews_regressions_first_and_still_checks_an_unflagged_sample() {
    let pool = fixture().await;
    for index in 1..=9 {
        sqlx::query(
            "INSERT INTO dream_task_signals(task_id,detector,signature,occurrences)
                     VALUES('first','tool_failure',?1,1)",
        )
        .bind(index.to_string())
        .execute(&*pool)
        .await
        .unwrap();
    }
    task(&pool, "sample", 0).await;
    sqlx::query(
        "INSERT INTO dream_task_signals(task_id,detector,signature,occurrences)
                 VALUES('sample','exploration','sample',1)",
    )
    .execute(&*pool)
    .await
    .unwrap();
    queue::prioritize(&pool).await.unwrap();
    sqlx::query(
        "UPDATE dream_issues SET priority=0,status='reopened' WHERE detector='repeated_read'",
    )
    .execute(&*pool)
    .await
    .unwrap();
    let calls = scripted(&pool, vec![json!({
        "verdict":"guidance","finding":"A repeated action.","action":"Check earlier results.","sources":["e1"]
    }); 11], 100_000).await;
    assert_eq!(calls.len(), 11);
    assert!(calls[0].to_string().contains("repeated_read"));
    assert!(calls[9].to_string().contains("exploration"));
    // The helper runs the reviewer twice. Only the remaining item is eligible on the second pass.
    let owner: String = sqlx::query_scalar(
        "SELECT i.detector FROM dream_issues i JOIN dream_priority_sources p ON p.issue_id=i.id",
    )
    .fetch_one(&*pool)
    .await
    .unwrap();
    assert_eq!(owner, "repeated_read");
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM dream_reviews WHERE verdict='watching'")
            .fetch_one(&*pool)
            .await
            .unwrap(),
        10
    );
}
