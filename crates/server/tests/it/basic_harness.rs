//! Main's default harness (ADR 0045): a real HTTP turn sends only the basic tools, every schema
//! at once, and a system prompt that points at the `rushdino` CLI instead of RushDino tools.
//!
//! Failure modes this guards:
//! - Main still receives `task`, `project`, `command` or `tool_search` schemas;
//! - the prompt still asks Main to discover schemas with `tool_search`;
//! - Memory is imported into the turn instead of loading passively: a related Memory record must
//!   reach the model only as a short recall hint just before the user's message (ADR 0051).

use crate::support;
use crate::support::signed::serve;

use std::sync::{Arc, Mutex};

use axum::{extract::State, http::header, response::IntoResponse, routing::post, Json, Router};
use rushdino_common::config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile};
use rushdino_common::{AppConfig, CredentialsConfig};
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
async fn main_turns_send_the_basic_tools() {
    let captured: Captured = Arc::default();
    let mock = serve(
        Router::new()
            .merge(crate::support::responses_mock::routes(post(reply)))
            .with_state(captured.clone()),
    )
    .await;
    let home = tempfile::tempdir().expect("temp home");
    let profile = ProviderProfile {
        id: "basic-mock".to_owned(),
        name: "basic-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("{mock}/v1")),
    };
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    let mut config = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    config.profiles = vec![profile];
    config.chat_model_choice = Some(support::chat_on("basic-mock", "basic-model"));
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "basic-mock".to_owned(),
        ProfileSecrets {
            access_token: Some("test-key".to_owned()),
            ..Default::default()
        },
    );
    // An old MEMORY.md is imported into SQLite when the app starts, then recalled from there.
    std::fs::write(
        home.path().join("MEMORY.md"),
        "The price page lists every plan in euros. PRIVATE_TAIL_MARKER\n",
    )
    .unwrap();
    let app = support::build_test_app(home.path(), config, credentials).await;
    assert!(home.path().join("MEMORY.md.imported").exists());
    let base = serve(app).await;
    let client = reqwest::Client::new();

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
        "read",
        "request_user_input",
        "team_tasks",
        "manage_bots",
        "memory",
        "generate_image",
        "space",
        "capabilities",
        "browser",
        "channel_send",
        "channel_roles",
    ] {
        assert!(
            names.iter().any(|name| name == basic),
            "{basic} missing: {names:?}"
        );
    }
    // Tools that work only in a channel turn stay out of an operator chat.
    for channel_only in [
        "channel_history",
        "channel_react",
        "channel_delivery",
        "channel_summary",
    ] {
        assert!(
            !names.iter().any(|name| name == channel_only),
            "{channel_only} offered outside a channel turn: {names:?}"
        );
    }
    for gone in [
        "write",
        "edit",
        "glob",
        "grep",
        "background_process",
        "task",
        "project",
        "command",
        "tool_search",
        "agent_team",
        "build_space",
        "research_space",
        "office_space",
        "design_space",
    ] {
        assert!(
            !names.iter().any(|name| name == gone),
            "{gone} still sent: {names:?}"
        );
    }
    let system = system_text(&request);
    assert!(
        !system.contains("Tool name index") && !system.contains("operator-only"),
        "the tool schemas list the tools and the server refuses operator-only actions: {system}"
    );
    assert!(!system.contains("Use tool_search"), "{system}");

    // Memory loads passively: only a recall hint, right before the user's message.
    assert!(
        !system.contains("PRIVATE_TAIL_MARKER"),
        "Memory was imported: {system}"
    );
    let messages = request["messages"].as_array().unwrap();
    let text = |message: &Value| message["content"].as_str().unwrap_or_default().to_owned();
    let last = messages.last().unwrap();
    assert!(
        text(last).contains("price page"),
        "the user's message stays last: {last}"
    );
    let hint = messages
        .iter()
        .find(|message| text(message).contains("## Recall hint"))
        .unwrap_or_else(|| panic!("no recall hint: {request}"));
    assert!(
        text(hint).contains("- Memory: \"The price page lists every plan in euros."),
        "{hint}"
    );
    assert!(text(hint).contains("`memory` tool"), "{hint}");
    let hint_at = messages.iter().position(|message| message == hint).unwrap();
    assert!(
        hint_at + 3 >= messages.len(),
        "the hint sits at the tail: {request}"
    );
}
