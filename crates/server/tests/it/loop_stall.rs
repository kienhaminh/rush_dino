//! Loop stalls and max-iteration turns.
//!
//! - A turn that calls the same tool with the same arguments three times in a
//!   row does not run the third call: its `tool_call` span is `error` /
//!   `loop_stall`, the model sees the refusal, and the turn wraps up with a
//!   no-tools answer. The root stays `ok` and carries `loopStall: true`.
//! - Three identical calls in one response are refused the same way.
//! - The same repetition inside a delegation wraps up the delegation; the
//!   delegating turn gets its answer through the `delegate` call.
//! - A turn that reaches `max_iterations` still answers, stays `ok`, and
//!   carries `maxIterationsReached: true`.
//! - `[limits] repeated_tool_calls` raises the threshold; a partial `[limits]`
//!   section keeps the other defaults.
//!
//! Failure modes this guards:
//! - the stall ends the turn with an error instead of an answer;
//! - the repeated call still runs, or a call before the limit is refused;
//! - the refusal never reaches the model, or tools stay offered after it;
//! - the root closes `error`, or without `loopStall`, or as `maxIterationsReached`;
//! - a stalled delegate fails the delegation or the delegating turn;
//! - varied arguments are mistaken for a loop, or max iterations becomes an error;
//! - a `[limits]` section without the new key fails to load or loses it.
//!
//! Writes `loop_stall_turn.json`, `loop_stall_burst.json`, `loop_stall_delegation.json`,
//! `loop_max_iterations.json`, and `loop_stall_config.json` to `$CARGO_TARGET_TMPDIR`.
use crate::support;
use crate::support::text_of;
use crate::support::{server::write_artifact, signed, signed::serve};

use std::{path::Path, time::Duration};

use axum::{
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use futures::{SinkExt, StreamExt};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
};

const MODEL: &str = "gpt-6-astra";
const SECRET: &str = "loop-stall-secret";

fn sse(delta: Value) -> Response {
    let usage = json!({
        "id": "x", "object": "chat.completion.chunk", "choices": [],
        "usage": {"prompt_tokens": 100, "completion_tokens": 10, "total_tokens": 110},
    });
    format!("data: {delta}\n\ndata: {usage}\n\ndata: [DONE]\n\n").into_response()
}

fn text(content: &str) -> Response {
    sse(json!({
        "id": "x", "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": content}, "finish_reason": "stop"}],
    }))
}

fn tool_call(id: String, name: &str, arguments: Value) -> Response {
    tool_calls(vec![(id, name, arguments)])
}

fn tool_calls(calls: Vec<(String, &str, Value)>) -> Response {
    let calls: Vec<Value> = calls
        .into_iter()
        .enumerate()
        .map(|(index, (id, name, arguments))| {
            json!({
                "index": index, "id": id, "type": "function",
                "function": {"name": name, "arguments": arguments.to_string()},
            })
        })
        .collect();
    sse(json!({
        "id": "x", "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"tool_calls": calls}, "finish_reason": "tool_calls"}],
    }))
}

/// A user message the person sent, not runtime context such as the wrap-up notice.
fn is_user_input(message: &Value) -> bool {
    message["role"] == "user" && !text_of(message).starts_with("[runtime context")
}

async fn mock_completions(Json(body): Json<Value>) -> Response {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let system = messages.first().map(text_of).unwrap_or_default();
    let last_user = messages
        .iter()
        .rev()
        .find(|m| is_user_input(m))
        .map(text_of)
        .unwrap_or_default();
    let tool_results = messages
        .iter()
        .rev()
        .take_while(|m| !is_user_input(m))
        .filter(|m| m["role"] == "tool")
        .count();
    let refused = messages
        .iter()
        .rev()
        .take_while(|m| !is_user_input(m))
        .any(|m| m["role"] == "tool" && text_of(m).contains("loop detected:"));
    let has_tools = body["tools"].as_array().is_some_and(|t| !t.is_empty());
    if !has_tools {
        if refused {
            return text("Stopped repeating glob.");
        }
        return text("Wrapped up after exploring.");
    }
    let id = format!("call_{tool_results}");
    if system.contains("You loop on glob.") {
        return tool_call(id, "glob", json!({"pattern": "*.md"}));
    }
    if last_user.contains("loop please") {
        return tool_call(id, "glob", json!({"pattern": "*.md"}));
    }
    if last_user.contains("burst please") {
        return tool_calls(
            (0..4)
                .map(|n| {
                    (
                        format!("call_{tool_results}_{n}"),
                        "glob",
                        json!({"pattern": "*.md"}),
                    )
                })
                .collect(),
        );
    }
    if last_user.contains("pivot please") {
        if tool_results >= 4 {
            return text("");
        }
        if refused {
            return tool_call(id, "send_user", json!({"text": "Pivoted after refusal."}));
        }
        return tool_call(id, "glob", json!({"pattern": "*.md"}));
    }
    if last_user.contains("delegate loop") {
        if tool_results > 0 {
            return text("Delegation settled.");
        }
        return tool_call(
            id,
            "delegate",
            json!({"agent_name": "looper", "task": "Find the markdown files"}),
        );
    }
    if last_user.contains("wander please") {
        return tool_call(id, "glob", json!({"pattern": format!("*.{tool_results}")}));
    }
    if last_user.contains("four times please") {
        if tool_results >= 4 {
            return text("Done after four identical calls.");
        }
        return tool_call(id, "glob", json!({"pattern": "*.md"}));
    }
    text("ok")
}

async fn get(client: &reqwest::Client, url: String) -> Value {
    let response = client
        .get(&url)
        .header(
            "authorization",
            signed::authorization(SECRET, "GET", &signed::path_of(&url), b""),
        )
        .send()
        .await
        .expect("GET");
    assert!(
        response.status().is_success(),
        "GET {url}: {}",
        response.status()
    );
    response.json().await.expect("JSON body")
}

async fn post_json(client: &reqwest::Client, url: String, body: Value) -> Value {
    let bytes = serde_json::to_vec(&body).expect("serialize body");
    let response = client
        .post(&url)
        .header("content-type", "application/json")
        .header(
            "authorization",
            signed::authorization(SECRET, "POST", &signed::path_of(&url), &bytes),
        )
        .body(bytes)
        .send()
        .await
        .expect("POST");
    let status = response.status();
    let body: Value = response.json().await.unwrap_or(Value::Null);
    assert!(status.is_success(), "{url}: {status} {body}");
    body
}

/// Sends one chat message and returns the final `assistant_message` or `error` frame.
async fn turn(base: &str, message: &str) -> Value {
    let ws_url = base.replacen("http://", "ws://", 1) + "/api/ws/chat";
    let mut request = ws_url.into_client_request().expect("websocket request");
    request.headers_mut().insert(
        "authorization",
        signed::authorization(SECRET, "GET", "/api/ws/chat", b"")
            .parse()
            .unwrap(),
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
                Some("assistant_message") | Some("error") => return payload,
                _ => {}
            }
        }
        panic!("socket closed before the reply");
    })
    .await
    .expect("reply within timeout");
    let _ = socket.close(None).await;
    outcome
}

async fn start_app(home: &Path, config_toml: &str) -> (String, AppConfig) {
    let mock = serve(
        Router::new().merge(crate::support::responses_mock::routes(post(
            mock_completions,
        ))),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("create home");
    let config_path = home.join("config.toml");
    let mut raw = std::fs::read_to_string(&config_path).unwrap_or_default();
    raw.push('\n');
    raw.push_str(config_toml);
    std::fs::write(&config_path, raw).expect("write config");
    let mut config = AppConfig::load_from_path(&config_path).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "loop-mock".to_owned(),
        name: "loop-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{mock}/v1")),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "loop-mock".to_owned(),
        model: MODEL.to_owned(),
    });
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "loop-mock".to_owned(),
        ProfileSecrets {
            api_key: Some("test-key".to_owned()),
            access_token: None,
            refresh_token: None,
            token_expires_at: None,
        },
    );
    let loaded = config.clone();
    let base = serve(support::build_test_app(home, config, credentials).await).await;
    (base, loaded)
}

fn children_of(node: &Value) -> Vec<&Value> {
    node["children"]
        .as_array()
        .map(|items| items.iter().collect())
        .unwrap_or_default()
}

fn tool_calls_named<'a>(node: &'a Value, name: &str) -> Vec<&'a Value> {
    children_of(node)
        .into_iter()
        .filter(|child| child["span"]["kind"] == "tool_call" && child["span"]["name"] == name)
        .collect()
}

/// The closed trace of the latest turn in the `desktop` conversation.
async fn settled_turn_trace(client: &reqwest::Client, base: &str) -> Value {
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
                    let tree = get(client, format!("{base}/api/traces/{trace_id}")).await;
                    let open = children_of(&tree["root"])
                        .iter()
                        .any(|child| child["span"]["status"] == "running");
                    // Runtime completion can project a terminal root before the
                    // queued trace finish writes its final output and attributes.
                    if !open && tree["root"]["span"]["outputExcerpt"].is_string() {
                        return tree;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("turn trace closes")
}

/// Splits repeated `glob` calls into those refused as a loop and the two that ran.
fn refused_third_glob(case: &str, node: &Value) -> (Value, Vec<Value>) {
    let globs = tool_calls_named(node, "glob");
    let (refused, ran): (Vec<_>, Vec<_>) = globs
        .into_iter()
        .map(|glob| glob["span"].clone())
        .partition(|span| span["failureClass"] == "loop_stall");
    assert_eq!(ran.len(), 2, "{case}: {node}");
    assert_eq!(refused.len(), 2, "{case}: {node}");
    let refused = refused.into_iter().next().unwrap_or_default();
    assert_eq!(refused["status"], "error", "{case}: {refused}");
    let output = refused["outputExcerpt"].as_str().unwrap_or_default();
    assert!(output.contains("loop detected:"), "{case}: {refused}");
    assert!(output.contains("3 times in a row"), "{case}: {refused}");
    assert!(output.contains("not run"), "{case}: {refused}");
    (refused, ran)
}

fn assert_ran_ok(case: &str, ran: &[Value]) {
    for span in ran {
        assert_eq!(span["status"], "ok", "{case}: {span}");
        assert!(span["failureClass"].is_null(), "{case}: {span}");
    }
}

fn assert_wrapped_up_after_stall(case: &str, span: &Value) {
    assert_eq!(span["status"], "ok", "{case}: {span}");
    assert!(span["failureClass"].is_null(), "{case}: {span}");
    assert_eq!(span["attributes"]["loopStall"], true, "{case}: {span}");
    assert!(
        span["attributes"].get("maxIterationsReached").is_none(),
        "{case}: {span}"
    );
}

#[tokio::test]
async fn identical_tool_calls_wrap_up_the_turn() {
    for (case, message, artifact) in [
        ("across responses", "loop please", "loop_stall_turn.json"),
        ("in one response", "burst please", "loop_stall_burst.json"),
    ] {
        let home = tempfile::tempdir().expect("temp home");
        let (base, _) = start_app(home.path(), "").await;
        let client = reqwest::Client::new();

        let outcome = turn(&base, message).await;
        assert_eq!(outcome["type"], "assistant_message", "{case}: {outcome}");
        assert_eq!(
            outcome["content"], "Stopped repeating glob.",
            "{case}: {outcome}"
        );

        let tree = settled_turn_trace(&client, &base).await;
        let root = &tree["root"];
        assert_eq!(root["span"]["kind"], "request", "{case}: {root}");
        assert_wrapped_up_after_stall(case, &root["span"]);
        let (refused, ran) = refused_third_glob(case, root);
        assert_ran_ok(case, &ran);

        let failed = get(
            &client,
            format!("{base}/api/traces?conversationId=desktop&status=error&limit=5"),
        )
        .await;
        assert_eq!(
            failed["total"], 0,
            "{case}: a wrapped-up stall is not a failed turn: {failed}"
        );

        write_artifact(
            artifact,
            &json!({"case": case, "outcome": outcome, "refused": refused, "trace": tree, "failedRoots": failed}),
        );
    }

    let home = tempfile::tempdir().expect("temp home");
    let (base, _) = start_app(home.path(), "").await;
    let client = reqwest::Client::new();
    let outcome = turn(&base, "pivot please").await;
    assert_eq!(outcome["type"], "assistant_message", "pivot: {outcome}");
    assert_eq!(
        outcome["content"], "Pivoted after refusal.",
        "pivot: {outcome}"
    );
    let tree = settled_turn_trace(&client, &base).await;
    let root = &tree["root"];
    assert_eq!(root["span"]["status"], "ok", "pivot: {root}");
    assert!(
        root["span"]["attributes"].get("loopStall").is_none(),
        "pivot after soft refusal should not mark loopStall: {root}"
    );
    assert_eq!(tool_calls_named(root, "glob").len(), 3, "pivot: {root}");
    assert_eq!(
        tool_calls_named(root, "send_user").len(),
        1,
        "pivot: {root}"
    );
}

#[tokio::test]
async fn repeated_calls_inside_a_delegation_wrap_up_the_delegation() {
    let home = tempfile::tempdir().expect("temp home");
    let (base, _) = start_app(home.path(), "").await;
    let client = reqwest::Client::new();
    post_json(
        &client,
        format!("{base}/api/agents"),
        json!({
            "name": "looper",
            "description": "Gets stuck",
            "systemPrompt": "You loop on glob."
        }),
    )
    .await;

    let outcome = turn(&base, "delegate loop").await;
    assert_eq!(outcome["type"], "assistant_message", "{outcome}");
    assert_eq!(outcome["content"], "Delegation settled.", "{outcome}");

    let tree = settled_turn_trace(&client, &base).await;
    let root = &tree["root"];
    let delegation = children_of(root)
        .into_iter()
        .find(|child| child["span"]["kind"] == "delegation")
        .unwrap_or_else(|| panic!("delegation span under the turn: {root}"));
    assert_eq!(delegation["span"]["name"], "looper", "{delegation}");
    assert_wrapped_up_after_stall("delegation", &delegation["span"]);
    refused_third_glob("delegation", delegation);

    let delegate_calls = tool_calls_named(root, "delegate");
    assert_eq!(delegate_calls.len(), 1, "{root}");
    let delegate_call = &delegate_calls[0]["span"];
    assert_eq!(delegate_call["status"], "ok", "{delegate_call}");
    assert!(
        delegate_call["outputExcerpt"]
            .as_str()
            .is_some_and(|out| out.contains("Stopped repeating glob.")),
        "{delegate_call}"
    );

    assert_eq!(root["span"]["status"], "ok", "{root}");
    assert!(root["span"]["failureClass"].is_null(), "{root}");
    assert!(
        root["span"]["attributes"].get("loopStall").is_none(),
        "{root}"
    );

    write_artifact(
        "loop_stall_delegation.json",
        &json!({"outcome": outcome, "trace": tree}),
    );
}

#[tokio::test]
async fn max_iterations_turn_answers_and_is_marked_not_failed() {
    let home = tempfile::tempdir().expect("temp home");
    let (base, _) = start_app(home.path(), "[agent]\nmax_iterations = 3\n").await;
    let client = reqwest::Client::new();

    let outcome = turn(&base, "wander please").await;
    assert_eq!(outcome["type"], "assistant_message", "{outcome}");
    assert_eq!(
        outcome["content"], "Wrapped up after exploring.",
        "{outcome}"
    );

    let tree = settled_turn_trace(&client, &base).await;
    let root = &tree["root"];
    assert_eq!(root["span"]["status"], "ok", "{root}");
    assert!(root["span"]["failureClass"].is_null(), "{root}");
    assert_eq!(
        root["span"]["attributes"]["maxIterationsReached"], true,
        "{root}"
    );
    assert!(
        root["span"]["attributes"].get("loopStall").is_none(),
        "{root}"
    );
    assert_eq!(tool_calls_named(root, "glob").len(), 3, "{root}");

    write_artifact(
        "loop_max_iterations.json",
        &json!({"outcome": outcome, "trace": tree}),
    );
}

#[tokio::test]
async fn repeated_call_threshold_comes_from_a_partial_limits_section() {
    // A pre-ADR-0033 section holding only a removed spend cap still loads.
    let legacy = tempfile::tempdir().expect("temp home");
    std::fs::write(
        legacy.path().join("config.toml"),
        "[limits]\ndaily_usd_global = 1.5\n",
    )
    .expect("write config");
    let legacy_config = AppConfig::load_from_path(&legacy.path().join("config.toml"))
        .expect("partial [limits] loads");
    assert_eq!(legacy_config.limits.repeated_tool_calls, 3);

    let home = tempfile::tempdir().expect("temp home");
    let (base, loaded) = start_app(home.path(), "[limits]\nrepeated_tool_calls = 5\n").await;
    assert_eq!(loaded.limits.repeated_tool_calls, 5);
    let client = reqwest::Client::new();

    let outcome = turn(&base, "four times please").await;
    assert_eq!(outcome["type"], "assistant_message", "{outcome}");
    assert_eq!(
        outcome["content"], "Done after four identical calls.",
        "{outcome}"
    );
    let tree = settled_turn_trace(&client, &base).await;
    let root = &tree["root"];
    assert_eq!(root["span"]["status"], "ok", "{root}");
    assert_eq!(tool_calls_named(root, "glob").len(), 4, "{root}");

    write_artifact(
        "loop_stall_config.json",
        &json!({
            "legacyLimits": {
                "repeatedToolCalls": legacy_config.limits.repeated_tool_calls,
            },
            "raisedLimits": {
                "repeatedToolCalls": loaded.limits.repeated_tool_calls,
            },
            "outcome": outcome,
            "trace": tree,
        }),
    );
}
