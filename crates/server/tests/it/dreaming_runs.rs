//! Scheduled dreams expose read-only run history; a dream with nothing new since its
//! checkpoint is skipped, and subsequent dreams advance from their checkpoint
//! (ADR 0035, #315).
//!
//! Failure scenarios this E2E guards:
//! - a scope with no activity since its checkpoint is dreamed again instead of skipped;
//! - the retired manual trigger still accepts production API requests.
//!
//! Writes `$CARGO_TARGET_TMPDIR/dreaming_runs.json`.
use serde_json::json;

use crate::support::{dreaming::DreamEnv, server::write_artifact};

#[tokio::test]
async fn dreams_skip_idle_scopes_and_advance_from_the_checkpoint() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    let api = env.api();

    let fresh = env.dream().await;
    assert_eq!(fresh["status"], "skipped", "{fresh}");
    assert!(fresh.get("scope").is_none(), "{fresh}");
    assert_eq!(fresh["trigger"], "schedule");

    env.say("What is on today?", "Two meetings.").await;
    let active = env.dream().await;
    assert_eq!(active["status"], "completed", "{active}");
    let idle = env.dream().await;
    assert_eq!(idle["status"], "skipped", "{idle}");

    env.say("And tomorrow?", "Nothing yet.").await;
    let resumed = env.dream().await;
    assert_eq!(resumed["status"], "completed", "{resumed}");
    let caught_up = env.dream().await;
    assert_eq!(caught_up["status"], "skipped", "{caught_up}");

    let (post_status, _) = api
        .call(
            reqwest::Method::POST,
            "/api/dreams",
            Some(json!({"scope": "global"})),
        )
        .await;
    assert_eq!(post_status, 405);

    let runs = api.get("/api/dreams").await;
    let statuses: Vec<&str> = runs["runs"]
        .as_array()
        .expect("runs")
        .iter()
        .map(|run| run["status"].as_str().unwrap())
        .collect();
    assert_eq!(
        statuses,
        ["skipped", "completed", "skipped", "completed", "skipped"],
        "newest first"
    );
    write_artifact("dreaming_runs.json", &json!({"runs": runs}));
}

#[tokio::test]
async fn a_correction_is_traced_from_the_original_reply_to_the_dream_review() {
    use crate::support::{
        dreaming::{is_stage, label_of, noul},
        server::{open_db, wait_until},
    };
    let home = tempfile::tempdir().unwrap();
    let env = DreamEnv::start(home.path(), |_| {}).await;
    let pool = open_db(home.path()).await;
    env.jev.answer_with(|name, _, _| match name {
        "feedback" | "faithful" => Some(noul(0.99)),
        _ => None,
    });
    env.respond_with(|body| {
        if is_stage(body, "extract") {
            let label = label_of(body, "The deadline is Tuesday")?;
            return Some(
                json!({"observations":[{"source":label,"kind":"correction",
                "content":"The deadline is Tuesday."}]})
                .to_string(),
            );
        }
        if is_stage(body, "investigate") {
            return Some(
                json!({"verdict":"watching","finding":"One deadline was corrected.",
                "action":"Check for recurrence.","sources":["e1"]})
                .to_string(),
            );
        }
        is_stage(body, "propose").then(|| json!({"operations":[]}).to_string())
    });
    env.say("When is the deadline?", "Monday.").await;
    let original = wait_until("original assistant trace", || async {
        sqlx::query_scalar::<_, String>(
            "SELECT l.trace_id FROM trace_message_links l JOIN messages m ON m.id=l.message_id
             JOIN trace_spans s ON s.trace_id=l.trace_id AND s.kind='request'
             WHERE m.role='assistant' AND m.content='Monday.' AND s.ended_at IS NOT NULL",
        )
        .fetch_optional(&pool)
        .await
        .unwrap()
    })
    .await;
    env.say("The deadline is Tuesday.", "Understood.").await;
    let run = env.dream().await;
    assert_eq!(run["status"], "completed", "{run}");
    let issue:String = sqlx::query_scalar(
        "SELECT id FROM dream_issues WHERE detector='correction' AND status='watching' AND priority=1")
        .fetch_one(&pool).await.unwrap();
    wait_until("review span", || async {
        sqlx::query_scalar::<_, String>(
            "SELECT span_id FROM trace_spans WHERE kind='llm_call'
            AND json_extract(attributes_json,'$.dreamStage')='investigate'
            AND json_extract(attributes_json,'$.dreamIssue')=?1",
        )
        .bind(&issue)
        .fetch_optional(&pool)
        .await
        .unwrap()
    })
    .await;
    let report = env.api().get("/api/metrics/dreaming?range=24h").await;
    assert_eq!(report["issues"][0]["traceIds"], json!([original]));
    assert!(report["runs"][0]["stages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["stage"] == "investigate" && s["issueId"] == issue && s["calls"] == 1));
    assert_eq!(report["summary"]["improved"], 0);
}

#[tokio::test]
async fn spend_budget_defers_dream_without_llm_calls() {
    use chrono::Utc;
    use rushdino_agent::observations::{
        Evidence, NewObservation, ObservationKind, ObservationStore, Provenance,
    };
    use std::sync::Arc;

    let home = tempfile::tempdir().unwrap();
    let env = DreamEnv::start(home.path(), |config| {
        config.limits.daily_budget_usd = Some(0.05);
        config.limits.allow_over_budget = false;
    })
    .await;

    let pool = Arc::new(crate::support::server::open_db(home.path()).await);
    let store = ObservationStore::new(pool.clone());
    store
        .append(NewObservation {
            source_id: "budget-obs-1".into(),
            provenance: Provenance::User,
            kind: ObservationKind::Feedback,
            signal: None,
            content: "Keep responses concise.".into(),
            evidence: Evidence::default(),
        })
        .await
        .unwrap();

    sqlx::query(
        "INSERT INTO service_usage (service, operation, estimated_cost_usd, created_at) \
         VALUES ('tinyfish', 'web_search', 0.50, ?1)",
    )
    .bind(Utc::now().to_rfc3339())
    .execute(pool.as_ref())
    .await
    .unwrap();

    let run = env.dream().await;
    assert_eq!(run["status"], "deferred", "{run}");
    assert!(run["detail"]
        .as_str()
        .unwrap_or_default()
        .contains("spend budget"));
    assert!(env.llm.requests.lock().unwrap().is_empty());
}
