//! Resetting a session while its lane is busy, through the production
//! router, run workers and a recorded LLM. Writes `session_reset_*.json` to
//! `$CARGO_TARGET_TMPDIR`.
//!
//! Failure modes this guards:
//! - a reset deletes the run in flight; when its model call returns,
//!   finalizing fails and the lane is never released, so every later
//!   message in the chat queues until restart, whether the call succeeded
//!   or failed;
//! - a reset deletes an ordinary run queued behind a Project result
//!   synthesis it keeps; when the synthesis ends the lane starts the
//!   deleted run and stays held.
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

use crate::support::{server::write_artifact, tool_llm::ToolHarness};

async fn send(h: &ToolHarness, message: &str, project: Option<&str>) -> String {
    let (status, run) = h
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({"message": message, "conversationId": "desktop", "projectId": project})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{run}");
    run["id"].as_str().expect("run id").to_owned()
}

async fn wait(h: &ToolHarness, run: &str) -> Value {
    h.api
        .get(&format!(
            "/api/runs/{run}/wait?timeoutMs=20000&requireTerminal=true"
        ))
        .await
}

async fn reset(h: &ToolHarness) {
    let (status, _) = h
        .api
        .call(Method::POST, "/api/sessions/desktop/reset", None)
        .await;
    assert!(status.is_success(), "{status}");
}

#[tokio::test]
async fn a_reset_mid_turn_leaves_the_chat_usable() {
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    *h.llm.no_tools_reply.lock().unwrap() = Some("Done.".into());

    let held = h.llm.pause_request_containing("reset while thinking");
    send(&h, "reset while thinking", None).await;
    held.wait_for_request().await;
    reset(&h).await;
    held.release();

    let after = send(&h, "after the reset", None).await;
    let finished = wait(&h, &after).await;
    assert_eq!(finished["state"], "completed");
    write_artifact("session_reset_mid_turn.json", &json!({"after": finished}));
    h.stop().await;
}

#[tokio::test]
async fn a_reset_before_a_failed_model_call_leaves_the_chat_usable() {
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    *h.llm.no_tools_reply.lock().unwrap() = Some("Done.".into());

    // The run fails once the reset has deleted it, so its failure cannot be
    // recorded.
    let held = h.llm.pause_request_containing("fail after the reset");
    send(&h, "fail after the reset", None).await;
    held.wait_for_request().await;
    reset(&h).await;
    h.llm
        .fail_next_reply
        .store(true, std::sync::atomic::Ordering::Release);
    held.release();

    let after = send(&h, "after the failure", None).await;
    let finished = wait(&h, &after).await;
    assert_eq!(finished["state"], "completed");
    write_artifact(
        "session_reset_failed_call.json",
        &json!({"after": finished}),
    );
    h.stop().await;
}

#[tokio::test]
async fn a_reset_drops_the_message_queued_behind_a_project_answer() {
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    *h.llm.no_tools_reply.lock().unwrap() = Some("Done.".into());
    let (project, _) = h.create_project("Reset").await;

    // Main's answer is synthesized in the desktop lane; hold it there.
    let answering = h.llm.pause_request_containing("project_run_id");
    let request = send(&h, "project request", Some(&project)).await;
    answering.wait_for_request().await;
    let queued = send(&h, "queued behind the answer", None).await;
    reset(&h).await;
    answering.release();
    h.message_in("desktop", &format!("project-result-{request}"))
        .await;
    let kept: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM runtime_runs WHERE id=?)")
        .bind(&queued)
        .fetch_one(h.state.pool().as_ref())
        .await
        .expect("queued run");
    assert!(!kept, "the reset deleted the queued run");

    let after = send(&h, "after the reset", None).await;
    let finished = wait(&h, &after).await;
    assert_eq!(finished["state"], "completed");
    write_artifact(
        "session_reset_queued.json",
        &json!({"request": request, "queued": queued, "after": finished}),
    );
    h.stop().await;
}
