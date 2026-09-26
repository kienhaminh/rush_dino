//! Loop stalls and max-iteration turns.
//!
//! - A turn that calls the same tool with the same arguments three times in a
//!   row stops with an error; its root span is `error` / `loop_stall` and
//!   points at the last repeated `tool_call`.
//! - The same repetition inside a delegation fails the delegation span as
//!   `loop_stall`; the delegating turn's `delegate` call points at it and the
//!   turn still answers.
//! - A turn that reaches `max_iterations` still answers, stays `ok`, and
//!   carries `maxIterationsReached: true`.
//! - `[limits] repeated_tool_calls` raises the threshold; a partial `[limits]`
//!   section keeps the other defaults.
//!
//! Failure modes this guards:
//! - the stall is detected but the root closes `ok` or with another class;
//! - the cause points at the first repeat, the llm_call, or nothing;
//! - a stalled delegate reads as a plain tool error, or kills the delegating turn;
//! - varied arguments are mistaken for a loop, or max iterations becomes an error;
//! - a `[limits]` section without the new key fails to load or loses it.
//!
//! Writes `loop_stall_turn.json`, `loop_stall_delegation.json`,
//! `loop_max_iterations.json`, and `loop_stall_config.json` to `$CARGO_TARGET_TMPDIR`.
use crate::support;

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
use rushdino_security::auth_hmac::{canonical_message, compute_hmac};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
};

const MODEL: &str = "gpt-6-astra";
const SECRET: &str = "loop-stall-secret";

fn text_of(message: &Value) -> String {
    match &message["content"] {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    }
}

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
    sse(json!({
        "id": "x", "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 0, "id": id, "type": "function",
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
    let tool_results = messages
        .iter()
        .rev()
        .take_while(|m| m["role"] != "user")
        .filter(|m| m["role"] == "tool")
        .count();
    let has_tools = body["tools"].as_array().is_some_and(|t| !t.is_empty());
    if !has_tools {
        return text("Wrapped up after exploring.");
    }
    let id = format!("call_{tool_results}");
    if system.contains("You loop on glob.") {
        return tool_call(id, "glob", json!({"pattern": "*.md"}));
    }
    if last_user.contains("loop please") {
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

async fn serve(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    format!("http://{addr}")
}

fn authorization(method: &str, path: &str, body: &[u8]) -> String {
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock after epoch")
        .as_secs();
    let nonce = uuid::Uuid::new_v4().to_string();
    let signature = compute_hmac(
        SECRET.as_bytes(),
        &canonical_message(timestamp, &nonce, method, path, body),
    );
    format!("HMAC-SHA256 {timestamp}.{nonce}.{signature}")
}

fn path_of(url: &str) -> String {
    let path = url.splitn(4, '/').nth(3).unwrap_or_default();
    format!("/{}", path.split('?').next().unwrap_or_default())
}

async fn get(client: &reqwest::Client, url: String) -> Value {
    let response = client
        .get(&url)
        .header("authorization", authorization("GET", &path_of(&url), b""))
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
            authorization("POST", &path_of(&url), &bytes),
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
    let mock = serve(Router::new().route("/v1/chat/completions", post(mock_completions))).await;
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
        default_model: MODEL.to_owned(),
        base_url: Some(format!("{mock}/v1")),
    }];
    config.default_profile_id = Some("loop-mock".to_owned());
    config.security.hmac_auth_enabled = true;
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

fn write_artifact(name: &str, payload: &Value) {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&path, serde_json::to_string_pretty(payload).unwrap()).expect("write artifact");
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
                    if !open {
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

#[tokio::test]
async fn repeated_identical_tool_calls_stop_the_turn_as_loop_stall() {
    let home = tempfile::tempdir().expect("temp home");
    let (base, _) = start_app(home.path(), "").await;
    let client = reqwest::Client::new();

    let outcome = turn(&base, "loop please").await;
    assert_eq!(outcome["type"], "error", "{outcome}");
    let message = outcome["message"].as_str().unwrap_or_default();
    assert!(message.starts_with("loop detected:"), "{outcome}");
    assert!(message.contains("`glob`"), "{outcome}");
    assert!(message.contains("3 times in a row"), "{outcome}");

    let tree = settled_turn_trace(&client, &base).await;
    let root = &tree["root"];
    assert_eq!(root["span"]["kind"], "request", "{root}");
    assert_eq!(root["span"]["status"], "error", "{root}");
    assert_eq!(root["span"]["failureClass"], "loop_stall", "{root}");
    let globs = tool_calls_named(root, "glob");
    assert_eq!(globs.len(), 3, "{root}");
    assert_eq!(
        root["span"]["attributes"]["causedBySpanId"], globs[2]["span"]["spanId"],
        "{root}"
    );
    assert!(
        root["span"]["attributes"]
            .get("maxIterationsReached")
            .is_none(),
        "{root}"
    );

    let failed = get(
        &client,
        format!("{base}/api/traces?conversationId=desktop&status=error&limit=5"),
    )
    .await;
    assert_eq!(failed["total"], 1, "stall counts as a failure: {failed}");

    write_artifact(
        "loop_stall_turn.json",
        &json!({"outcome": outcome, "trace": tree, "failedRoots": failed}),
    );
}

#[tokio::test]
async fn repeated_calls_inside_a_delegation_fail_the_delegation_not_its_turn() {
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
    assert_eq!(delegation["span"]["status"], "error", "{delegation}");
    assert_eq!(
        delegation["span"]["failureClass"], "loop_stall",
        "{delegation}"
    );
    let globs = tool_calls_named(delegation, "glob");
    assert_eq!(globs.len(), 3, "{delegation}");
    assert_eq!(
        delegation["span"]["attributes"]["causedBySpanId"], globs[2]["span"]["spanId"],
        "{delegation}"
    );

    let delegate_calls = tool_calls_named(root, "delegate");
    assert_eq!(delegate_calls.len(), 1, "{root}");
    let delegate_call = &delegate_calls[0]["span"];
    assert_eq!(delegate_call["status"], "error", "{delegate_call}");
    assert_eq!(
        delegate_call["failureClass"], "loop_stall",
        "{delegate_call}"
    );
    assert_eq!(
        delegate_call["attributes"]["causedBySpanId"], delegation["span"]["spanId"],
        "{delegate_call}"
    );
    assert!(
        delegate_call["outputExcerpt"]
            .as_str()
            .is_some_and(|out| out.contains("loop detected:")),
        "{delegate_call}"
    );

    assert_eq!(root["span"]["status"], "ok", "{root}");
    assert!(root["span"]["failureClass"].is_null(), "{root}");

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
    assert_eq!(tool_calls_named(root, "glob").len(), 3, "{root}");

    write_artifact(
        "loop_max_iterations.json",
        &json!({"outcome": outcome, "trace": tree}),
    );
}

#[tokio::test]
async fn repeated_call_threshold_comes_from_a_partial_limits_section() {
    let spend_only = tempfile::tempdir().expect("temp home");
    std::fs::write(
        spend_only.path().join("config.toml"),
        "[limits]\ndaily_usd_global = 1.5\n",
    )
    .expect("write config");
    let spend_config = AppConfig::load_from_path(&spend_only.path().join("config.toml"))
        .expect("partial [limits] loads");
    assert_eq!(spend_config.limits.daily_usd_global, Some(1.5));
    assert_eq!(spend_config.limits.repeated_tool_calls, 3);

    let home = tempfile::tempdir().expect("temp home");
    let (base, loaded) = start_app(home.path(), "[limits]\nrepeated_tool_calls = 5\n").await;
    assert_eq!(loaded.limits.repeated_tool_calls, 5);
    assert_eq!(loaded.limits.daily_usd_global, None);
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
            "spendOnlyLimits": {
                "dailyUsdGlobal": spend_config.limits.daily_usd_global,
                "repeatedToolCalls": spend_config.limits.repeated_tool_calls,
            },
            "raisedLimits": {
                "dailyUsdGlobal": loaded.limits.daily_usd_global,
                "repeatedToolCalls": loaded.limits.repeated_tool_calls,
            },
            "outcome": outcome,
            "trace": tree,
        }),
    );
}
