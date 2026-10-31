//! Main's default harness (ADR 0045): a real HTTP turn sends only the basic tools, every schema
//! at once, and a system prompt that points at the `rushdino` CLI instead of RushDino tools.
//!
//! Failure modes this guards:
//! - Main still receives `task`, `project`, `command` or `tool_search` schemas;
//! - the prompt still asks Main to discover schemas with `tool_search`;
//! - switching `agent.tool_scope` through the config API does not reach the next turn.

use crate::support;
use crate::support::signed::serve;

use std::sync::{Arc, Mutex};

use axum::{extract::State, http::header, response::IntoResponse, routing::post, Json, Router};
use rushdino_common::config::{AuthMethod, Provider, ProviderProfile};
use serde_json::{json, Value};

type Captured = Arc<Mutex<Vec<Value>>>;

async fn reply(State(captured): State<Captured>, Json(body): Json<Value>) -> impl IntoResponse {
    captured.lock().unwrap().push(body);
    let chunk = json!({"id": "basic", "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": "Done."}, "finish_reason": "stop"}]});
    (
        [(header::CONTENT_TYPE, "text/event-stream")],
        format!("data: {chunk}\n\ndata: [DONE]\n\n"),
    )
}

fn tool_names(request: &Value) -> Vec<String> {
    let mut names: Vec<String> = request["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tool| tool["function"]["name"].as_str().map(str::to_owned))
        .collect();
    names.sort();
    names
}

fn system_text(request: &Value) -> String {
    request["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|message| message["role"] == "system" || message["role"] == "developer")
        .filter_map(|message| message["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn main_turns_send_the_basic_tools_and_point_at_the_cli() {
    let captured: Captured = Arc::default();
    let mock = serve(
        Router::new()
            .route("/v1/chat/completions", post(reply))
            .with_state(captured.clone()),
    )
    .await;
    let home = tempfile::tempdir().expect("temp home");
    let profile = ProviderProfile {
        id: "basic-mock".to_owned(),
        name: "basic-mock".to_owned(),
        provider_kind: Provider::Ollama,
        auth_method: AuthMethod::None,
        base_url: Some(mock.clone()),
    };
    let app = support::create_test_app(home.path(), vec![profile], "basic-model").await;
    let base = serve(app).await;
    let client = reqwest::Client::new();
    let patched = client
        .patch(format!("{base}/api/config"))
        .json(&json!({"agent": {"tool_scope": "basic"}}))
        .send()
        .await
        .expect("set tool scope");
    assert!(
        patched.status().is_success(),
        "{}",
        patched.text().await.unwrap()
    );

    let turn = client
        .post(format!("{base}/api/chat"))
        .json(&json!({"message": "Create a task to write the price page."}))
        .send()
        .await
        .expect("chat");
    assert!(turn.status().is_success(), "{}", turn.text().await.unwrap());

    let request = captured
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("provider request");
    let names = tool_names(&request);
    for basic in [
        "bash",
        "edit",
        "glob",
        "grep",
        "read",
        "write",
        "request_user_input",
    ] {
        assert!(
            names.iter().any(|name| name == basic),
            "{basic} missing: {names:?}"
        );
    }
    for gone in [
        "task",
        "project",
        "workflow",
        "command",
        "tool_search",
        "agent_team",
    ] {
        assert!(
            !names.iter().any(|name| name == gone),
            "{gone} still sent: {names:?}"
        );
    }
    let system = system_text(&request);
    assert!(system.contains("`rushdino` CLI in bash"), "{system}");
    assert!(!system.contains("Use tool_search"), "{system}");
}
