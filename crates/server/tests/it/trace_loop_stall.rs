//! Repeated identical tool calls stop a turn as `loop_stall`; reaching
//! `max_iterations` does not fail it.
//!
//! - A turn that calls the same tool with the same arguments three times in a
//!   row stops with an error; its root is `error` / `loop_stall` and points at
//!   the last repeated `tool_call`.
//! - The same repetition inside a delegation fails the `delegation` span and
//!   the delegating turn, whose root points at the delegation.
//! - A turn that runs out of iterations still answers; its root is `ok` with
//!   `maxIterationsReached: true`.
//! - A partial `[limits]` section sets the threshold and keeps other defaults.
//!
//! Failure modes this guards:
//! - identical calls loop until `max_iterations` and the turn looks healthy;
//! - the root fails without a class or without pointing at the repeated call;
//! - a stalled delegate is swallowed as a tool error and the turn succeeds;
//! - calls with different arguments are mistaken for a stall;
//! - `max_iterations` is recorded as a failure, or the attribute is lost.
//!
//! Writes `trace_loop_stall.json`, `trace_loop_stall_delegation.json`,
//! `trace_max_iterations.json`, and `trace_loop_stall_threshold.json` to
//! `$CARGO_TARGET_TMPDIR`.
use std::time::Duration;

use axum::{response::Response, routing::post, Json, Router};
use futures::{SinkExt, StreamExt};
use rushdino_common::AppConfig;
use serde_json::{json, Value};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
};

use crate::trace_autonomous::{
    authorization, children_of, get, post_json, sse, start_app_configured, text, text_of,
    write_artifact,
};

fn call(messages: &[Value], name: &str, arguments: Value) -> Response {
    sse(json!({
        "id": "x", "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 0, "id": format!("call_{}", messages.len()), "type": "function",
            "function": {"name": name, "arguments": arguments.to_string()},
        }]}, "finish_reason": "tool_calls"}],
    }))
}

async fn mock_completions(Json(body): Json<Value>) -> Response {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let system = messages.first().map(text_of).unwrap_or_default();
    let last_user = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .map(text_of)
        .unwrap_or_default();
    let has_tools = body["tools"]
        .as_array()
        .is_some_and(|tools| !tools.is_empty());
    if system.contains("You spin in circles.") || last_user.contains("stall please") {
        return call(&messages, "cron_list", json!({}));
    }
    if last_user.contains("delegate spin") {
        if messages.last().is_some_and(|m| m["role"] == "tool") {
            return text("delegate returned");
        }
        return call(
            &messages,
            "delegate",
            json!({"agent_name": "spinner", "task": "Spin"}),
        );
    }
    if last_user.contains("keep going") {
        if !has_tools {
            return text("wrapped up after the limit");
        }
        return call(&messages, "cron_list", json!({"page": messages.len()}));
    }
    text("ok")
}

async fn start_app(home: &std::path::Path, configure: impl FnOnce(&mut AppConfig)) -> String {
    start_app_configured(
        home,
        Router::new().route("/v1/chat/completions", post(mock_completions)),
        configure,
    )
    .await
}

/// Sends one desktop turn and returns its final `assistant_message` or `error` frame.
async fn turn_outcome(base: &str, message: &str) -> Value {
    let ws_url = base.replacen("http://", "ws://", 1) + "/api/ws/chat";
    let mut request = ws_url.into_client_request().expect("websocket request");
    request.headers_mut().insert(
        "authorization",
        authorization("GET", "/api/ws/chat", b"").parse().unwrap(),
    );
    let (mut socket, _) = connect_async(request).await.expect("connect websocket");
    socket
        .send(Message::Text(
            json!({"conversation_id": "desktop", "message": message}).to_string(),
        ))
        .await
        .expect("send chat");
    let outcome = tokio::time::timeout(Duration::from_secs(30), async {
        while let Some(Ok(frame)) = socket.next().await {
            let Message::Text(text) = frame else { continue };
            let payload: Value = serde_json::from_str(&text).unwrap_or_default();
            match payload["type"].as_str() {
                Some("assistant_message") if payload.get("plan_id").is_none() => return payload,
                Some("error") => return payload,
                _ => {}
            }
        }
        panic!("socket closed before the outcome");
    })
    .await
    .expect("outcome within timeout");
    let _ = socket.close(None).await;
    outcome
}

async fn settled_turn_tree(client: &reqwest::Client, base: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let list = get(
                client,
                format!("{base}/api/traces?conversationId=desktop&limit=5"),
            )
            .await;
            if let Some(root) = list["items"].as_array().and_then(|items| items.first()) {
                if root["status"] != "running" {
                    let trace_id = root["traceId"].as_str().expect("traceId");
                    return get(client, format!("{base}/api/traces/{trace_id}")).await;
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("turn root closes")
}

fn tool_calls<'a>(node: &'a Value, name: &str) -> Vec<&'a Value> {
    children_of(node)
        .into_iter()
        .filter(|child| child["span"]["kind"] == "tool_call" && child["span"]["name"] == name)
        .collect()
}

/// Asserts `node` stalled on its last `cron_list` call after `threshold` calls.
fn assert_stalled_on_last_call(node: &Value, threshold: usize) {
    let span = &node["span"];
    assert_eq!(span["status"], "error", "{span}");
    assert_eq!(span["failureClass"], "loop_stall", "{span}");
    let calls = tool_calls(node, "cron_list");
    assert_eq!(calls.len(), threshold, "{node}");
    let last = calls
        .iter()
        .max_by_key(|call| call["span"]["startedAt"].as_str().unwrap_or_default())
        .expect("last call");
    assert_eq!(
        span["attributes"]["causedBySpanId"], last["span"]["spanId"],
        "{node}"
    );
}

#[tokio::test]
async fn repeated_identical_tool_calls_stop_the_turn_as_loop_stall() {
    let home = tempfile::tempdir().expect("temp home");
    let base = start_app(home.path(), |_| {}).await;
    let client = reqwest::Client::new();

    let outcome = turn_outcome(&base, "stall please").await;
    assert_eq!(outcome["type"], "error", "{outcome}");
    let message = outcome["message"].as_str().unwrap_or_default();
    assert!(message.contains("loop_stall"), "{outcome}");
    assert!(
        message.contains("cron_list was called 3 times in a row"),
        "{outcome}"
    );

    let tree = settled_turn_tree(&client, &base).await;
    let root = &tree["root"];
    assert_eq!(root["span"]["kind"], "request", "{root}");
    assert_stalled_on_last_call(root, 3);

    let stalls = get(&client, format!("{base}/api/traces?status=error")).await;
    assert_eq!(stalls["items"][0]["failureClass"], "loop_stall", "{stalls}");

    write_artifact(
        "trace_loop_stall.json",
        &json!({"outcome": outcome, "trace": tree}),
    );
}

#[tokio::test]
async fn stalled_delegation_fails_the_delegating_turn() {
    let home = tempfile::tempdir().expect("temp home");
    let base = start_app(home.path(), |_| {}).await;
    let client = reqwest::Client::new();
    post_json(
        &client,
        format!("{base}/api/agents"),
        json!({
            "name": "spinner",
            "description": "Spins",
            "systemPrompt": "You spin in circles.",
            "tools": "cron_list"
        }),
    )
    .await;

    let outcome = turn_outcome(&base, "delegate spin").await;
    assert_eq!(outcome["type"], "error", "{outcome}");
    assert!(
        outcome["message"]
            .as_str()
            .unwrap_or_default()
            .contains("loop_stall"),
        "{outcome}"
    );

    let tree = settled_turn_tree(&client, &base).await;
    let root = &tree["root"];
    let delegation = children_of(root)
        .into_iter()
        .find(|child| child["span"]["kind"] == "delegation")
        .unwrap_or_else(|| panic!("delegation span under the turn: {root}"));
    assert_eq!(delegation["span"]["agentId"], "spinner", "{delegation}");
    assert_stalled_on_last_call(delegation, 3);

    assert_eq!(root["span"]["status"], "error", "{root}");
    assert_eq!(root["span"]["failureClass"], "loop_stall", "{root}");
    assert_eq!(
        root["span"]["attributes"]["causedBySpanId"], delegation["span"]["spanId"],
        "{root}"
    );
    assert!(
        tool_calls(root, "delegate")
            .iter()
            .any(|call| call["span"]["status"] == "error"),
        "{root}"
    );

    write_artifact(
        "trace_loop_stall_delegation.json",
        &json!({"outcome": outcome, "trace": tree}),
    );
}

#[tokio::test]
async fn reaching_max_iterations_answers_and_stays_ok() {
    let home = tempfile::tempdir().expect("temp home");
    let base = start_app(home.path(), |config| config.agent.max_iterations = Some(3)).await;
    let client = reqwest::Client::new();

    let outcome = turn_outcome(&base, "keep going").await;
    assert_eq!(outcome["type"], "assistant_message", "{outcome}");
    assert_eq!(
        outcome["content"], "wrapped up after the limit",
        "{outcome}"
    );

    let tree = settled_turn_tree(&client, &base).await;
    let root = &tree["root"];
    let span = &root["span"];
    assert_eq!(span["status"], "ok", "{span}");
    assert!(span["failureClass"].is_null(), "{span}");
    assert_eq!(span["attributes"]["maxIterationsReached"], true, "{span}");
    assert!(span["attributes"]["causedBySpanId"].is_null(), "{span}");
    assert_eq!(tool_calls(root, "cron_list").len(), 3, "{root}");
    let llm_calls = children_of(root)
        .into_iter()
        .filter(|child| child["span"]["kind"] == "llm_call")
        .count();
    assert_eq!(llm_calls, 4, "three tool rounds plus the wrap-up: {root}");

    write_artifact(
        "trace_max_iterations.json",
        &json!({"outcome": outcome, "trace": tree}),
    );
}

#[tokio::test]
async fn partial_limits_section_sets_the_stall_threshold() {
    let home = tempfile::tempdir().expect("temp home");
    let partial = home.path().join("partial.toml");
    std::fs::write(&partial, "[limits]\nrepeated_tool_calls_before_stall = 2\n")
        .expect("write partial config");
    let loaded = AppConfig::load_from_path(&partial).expect("partial [limits] loads");
    assert_eq!(loaded.limits.repeated_tool_calls_before_stall, 2);
    assert_eq!(loaded.limits.consecutive_failures_before_pause, 3);
    assert_eq!(
        AppConfig::default().limits.repeated_tool_calls_before_stall,
        3
    );

    let limits = loaded.limits.clone();
    let base = start_app(home.path(), move |config| config.limits = limits).await;
    let client = reqwest::Client::new();

    let outcome = turn_outcome(&base, "stall please").await;
    assert_eq!(outcome["type"], "error", "{outcome}");
    assert!(
        outcome["message"]
            .as_str()
            .unwrap_or_default()
            .contains("cron_list was called 2 times in a row"),
        "{outcome}"
    );
    let tree = settled_turn_tree(&client, &base).await;
    assert_stalled_on_last_call(&tree["root"], 2);

    write_artifact(
        "trace_loop_stall_threshold.json",
        &json!({"limits": loaded.limits, "outcome": outcome, "trace": tree}),
    );
}
