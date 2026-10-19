//! The operator triggers a global dream over HTTP; a dream with nothing new since its
//! checkpoint is skipped, the kill switch stops it, and a dream resumes from its checkpoint
//! (ADR 0035, #315).
//!
//! Failure scenarios this E2E guards:
//! - a scope with no activity since its checkpoint is dreamed again instead of skipped;
//! - a dream advances its checkpoint while the kill switch is engaged, so the activity it
//!   never read is lost;
//! - an engaged kill switch lets a dream run;
//! - a malformed scope or an unknown Project is accepted.
//!
//! Writes `$CARGO_TARGET_TMPDIR/dreaming_runs.json`.
use serde_json::json;

use crate::support::{dreaming::DreamEnv, server::write_artifact};

#[tokio::test]
async fn dreams_skip_idle_scopes_and_stop_on_the_kill_switch() {
    let home = tempfile::tempdir().expect("temp home");
    let env = DreamEnv::start(home.path(), |_| {}).await;
    let api = env.api();

    let fresh = env.dream().await;
    assert_eq!(fresh["status"], "skipped", "{fresh}");
    assert_eq!(fresh["scope"], "global");
    assert_eq!(fresh["trigger"], "manual");

    env.say("What is on today?", "Two meetings.").await;
    let active = env.dream().await;
    assert_eq!(active["status"], "completed", "{active}");
    let idle = env.dream().await;
    assert_eq!(idle["status"], "skipped", "{idle}");

    env.say("And tomorrow?", "Nothing yet.").await;
    env.kill_switch(true).await;
    let stopped = env.dream().await;
    assert_eq!(stopped["status"], "stopped", "{stopped}");
    env.kill_switch(false).await;
    let resumed = env.dream().await;
    assert_eq!(resumed["status"], "completed", "{resumed}");
    let caught_up = env.dream().await;
    assert_eq!(caught_up["status"], "skipped", "{caught_up}");

    let (status, unknown) = api
        .call(
            reqwest::Method::POST,
            "/api/dreams",
            Some(json!({"scope": "elsewhere"})),
        )
        .await;
    assert_eq!(status, 404, "an unknown Project: {unknown}");
    let (status, malformed) = api
        .call(
            reqwest::Method::POST,
            "/api/dreams",
            Some(json!({"scope": "not a scope"})),
        )
        .await;
    assert_eq!(status, 400, "{malformed}");

    let runs = api.get("/api/dreams?scope=global").await;
    let statuses: Vec<&str> = runs["runs"]
        .as_array()
        .expect("runs")
        .iter()
        .map(|run| run["status"].as_str().unwrap())
        .collect();
    assert_eq!(
        statuses,
        [
            "skipped",
            "completed",
            "stopped",
            "skipped",
            "completed",
            "skipped"
        ],
        "newest first"
    );
    write_artifact(
        "dreaming_runs.json",
        &json!({"runs": runs, "unknownScope": unknown, "malformedScope": malformed}),
    );
}
