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
