//! A cron job run from a chat turn's `cron_manage run_now` counts toward the
//! job's auto-pause exactly like `POST /api/cron/:id/run`.
//!
//! Failure modes this guards:
//! - the tool run settles its receipt but never records the failure, so a job
//!   that fails every manual run is never paused;
//! - the tool run records the failure but does not pause the job at the limit;
//! - a successful tool run leaves an earlier failure streak in place.
//!
//! Writes `cron_tool_auto_pause.json` to `$CARGO_TARGET_TMPDIR`.
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use serde_json::{json, Value};

use crate::support::server::write_artifact;
use crate::trace_autonomous::{get, post_json, sse, start_app_with, text, text_of, turn};

const TARGET: &str = "cron target that fails until healed";

static CALLS: AtomicUsize = AtomicUsize::new(0);
static HEALED: AtomicBool = AtomicBool::new(false);

async fn mock_completions(Json(body): Json<Value>) -> Response {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let last = messages.last().cloned().unwrap_or_default();
    let last_user = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .map(text_of)
        .unwrap_or_default();
    if last_user.contains(TARGET) {
        if HEALED.load(Ordering::Relaxed) {
            return text("cron done");
        }
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": {"message": "mock refusal", "type": "invalid_request_error"}})),
        )
            .into_response();
    }
    if last["role"] == "tool" {
        return text("ran it");
    }
    if let Some(job_id) = last_user
        .split("run cron ")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
    {
        let call = CALLS.fetch_add(1, Ordering::Relaxed);
        return sse(json!({
            "id": "x", "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"tool_calls": [{
                "index": 0, "id": format!("call_cron_run_{call}"), "type": "function",
                "function": {
                    "name": "cron_manage",
                    "arguments": json!({"action": "run_now", "jobId": job_id}).to_string(),
                },
            }]}, "finish_reason": "tool_calls"}],
        }));
    }
    text("ok")
}

async fn job(client: &reqwest::Client, base: &str, id: &str) -> Value {
    get(client, format!("{base}/api/cron/{id}")).await["job"].clone()
}

#[tokio::test]
async fn cron_run_now_from_a_turn_counts_toward_auto_pause() {
    let home = tempfile::tempdir().expect("temp home");
    let base = start_app_with(
        home.path(),
        Router::new().route("/v1/chat/completions", post(mock_completions)),
    )
    .await;
    let client = reqwest::Client::new();
    let created = post_json(
        &client,
        format!("{base}/api/cron"),
        json!({
            "name": "Broken digest",
            "schedule": {"kind": "every", "interval_seconds": 3600},
            "target": {"kind": "agent_turn", "message": TARGET, "title": "Broken digest"},
            "enabled": true
        }),
    )
    .await;
    let id = created["id"].as_str().expect("cron id").to_owned();

    let mut counts = Vec::new();
    for _ in 0..3 {
        turn(&base, &format!("run cron {id} now")).await;
        counts.push(job(&client, &base, &id).await["consecutiveFailures"].clone());
    }
    let paused = job(&client, &base, &id).await;

    post_json(&client, format!("{base}/api/cron/{id}/resume"), json!({})).await;
    turn(&base, &format!("run cron {id} now")).await;
    let failed_once = job(&client, &base, &id).await;
    HEALED.store(true, Ordering::Relaxed);
    turn(&base, &format!("run cron {id} now")).await;
    let recovered = job(&client, &base, &id).await;

    write_artifact(
        "cron_tool_auto_pause.json",
        &json!({
            "failureCounts": counts,
            "paused": paused,
            "afterResumeAndOneFailure": failed_once,
            "afterSuccess": recovered,
        }),
    );

    assert_eq!(counts, vec![json!(1), json!(2), json!(3)], "{paused}");
    assert_eq!(paused["pausedReason"], "auto_paused_failures", "{paused}");
    assert_eq!(paused["state"], "paused", "{paused}");
    assert_eq!(failed_once["consecutiveFailures"], 1, "{failed_once}");
    assert_eq!(recovered["consecutiveFailures"], 0, "{recovered}");
    assert_eq!(recovered["pausedReason"], Value::Null, "{recovered}");
}
