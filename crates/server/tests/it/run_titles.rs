//! A finished Main turn gets a few-word title for Dino's recent activity when asked.
//!
//! Failure modes this guards:
//! - runs are titled without being asked, spending a model call per turn;
//! - asking twice calls the model twice;
//! - the model's quotes or closing period leak into the title.
use reqwest::Method;
use serde_json::{json, Value};

use crate::support::tool_llm::ToolHarness;

#[tokio::test]
async fn a_completed_main_turn_is_titled() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    *h.llm.no_tools_reply.lock().unwrap() = Some("\"Check the release notes.\"".into());
    let (status, run) = h
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({"message": "What changed in the last release?", "conversationId": "desktop"})),
        )
        .await;
    assert!(status.is_success(), "{run}");
    let id = run["id"].as_str().unwrap().to_owned();
    let (status, waited) = h
        .api
        .call(
            Method::GET,
            &format!("/api/runs/{id}/wait?timeoutMs=15000&requireTerminal=true"),
            None,
        )
        .await;
    assert_eq!(status, 200, "{waited}");
    let detail: Value = h.api.get(&format!("/api/runs/{id}")).await;
    assert!(
        detail["snapshot"]["summary"].is_null(),
        "titled before asked"
    );

    let path = format!("/api/runs/{id}/summary");
    let (status, titled) = h.api.call(Method::POST, &path, None).await;
    assert_eq!(status, 200, "{titled}");
    assert_eq!(titled["summary"], "Check the release notes");
    let requests = h.requests.lock().unwrap().len();
    let (_, again) = h.api.call(Method::POST, &path, None).await;
    assert_eq!(again["summary"], "Check the release notes");
    assert_eq!(h.requests.lock().unwrap().len(), requests, "titled twice");
    let detail: Value = h.api.get(&format!("/api/runs/{id}")).await;
    assert_eq!(detail["snapshot"]["summary"], "Check the release notes");
    h.stop().await;
}
