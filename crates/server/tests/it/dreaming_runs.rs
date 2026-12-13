//! Scheduled dreams expose read-only run history; a dream with nothing new since its
//! checkpoint is skipped, and subsequent dreams advance from their checkpoint
//! (ADR 0035, #315).
//!
//! Failure scenarios this E2E guards:
//! - a scope with no activity since its checkpoint is dreamed again instead of skipped;
//! - the retired manual trigger still accepts production API requests.
//!
//! Writes `$CARGO_TARGET_TMPDIR/dreaming_runs.json` and `dreaming_read_only.json`.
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
async fn manual_dreams_are_not_a_production_api() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |config| config.profiles.clear()).await;
    let (status, _) = env
        .api()
        .call(
            reqwest::Method::POST,
            "/api/dreams",
            Some(json!({"scope": "global"})),
        )
        .await;
    assert_eq!(status, 405);
    let history = env.api().get("/api/dreams").await;
    assert_eq!(history["runs"], json!([]));
    write_artifact(
        "dreaming_read_only.json",
        &json!({"postStatus": status.as_u16(), "history": history}),
    );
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
