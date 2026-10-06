//! Provider errors fail the call instead of returning as content.
//!
//! - A Workflow node whose provider fails before the stream starts (HTTP 400,
//!   429, 503, refused connection) ends with attempt `failed` and Run
//!   `failed`; an error event or dropped stream ends both `unknown`.
//! - `node_attempt` and `llm_call` spans carry class `provider_error`,
//!   `errorKind`, and `httpStatus`; the `workflow_run` span points at the attempt.
//! - A chat turn whose provider returns HTTP 400 shows the error to the
//!   operator and saves no assistant message with the error text.
//!
//! Failure modes this guards:
//! - error text committed as a `succeeded` node output and passed on;
//! - error text saved as an assistant message and fed into later turns;
//! - a definite failure left `unknown`, or a mid-stream one called `failed`;
//! - the `llm_call` span missing `provider_error` or the error kind.
//!
//! Writes `provider_error_plans.json` and `provider_error_chat.json` to
//! `$CARGO_TARGET_TMPDIR`.
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use futures::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
};

use crate::support::{server::write_artifact, signed};
use crate::trace_autonomous::{
    children_of, get, post_json, start_app_with, text, text_of, tool_call, turn, SECRET,
};

const MARKER: &str = "PROVIDER_FAILURE_MARKER";

type Requests = Arc<Mutex<Vec<Value>>>;

fn node_graph(mode: &str) -> Value {
    json!({
        "schemaVersion": 2,
        "objective": format!("Write a note ({mode})"),
        "criteria": ["The note is written"],
        "maxConcurrency": 1,
        "nodes": [
            {"id": "note", "capability": "agent", "instructions": format!("Write the note. FAIL_{mode}"), "dependsOn": [], "inputs": [], "outputs": ["note"], "timeoutSeconds": 60, "maxAttempts": 1}
        ]
    })
}

fn failing(status: u16) -> Response {
    (
        StatusCode::from_u16(status).expect("status"),
        Json(json!({"error": {"message": format!("{MARKER} status {status}")}})),
    )
        .into_response()
}

fn partial_stream(tail: &str) -> Response {
    let delta = json!({
        "id": "x", "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": "partial "}, "finish_reason": null}],
    });
    format!("data: {delta}\n\n{tail}").into_response()
}

async fn mock_completions(State(requests): State<Requests>, Json(body): Json<Value>) -> Response {
    requests.lock().unwrap().push(body.clone());
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let system = messages.first().map(text_of).unwrap_or_default();
    let last = messages.last().cloned().unwrap_or_default();
    let last_user = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .map(text_of)
        .unwrap_or_default();
    if system.contains("isolated workflow node") {
        return match last_user.split("FAIL_").nth(1).unwrap_or_default() {
            m if m.starts_with("400") => failing(400),
            m if m.starts_with("429") => failing(429),
            m if m.starts_with("503") => failing(503),
            m if m.starts_with("stream") => {
                let error = json!({"error": {"message": format!("{MARKER} overloaded")}});
                partial_stream(&format!("data: {error}\n\n"))
            }
            m if m.starts_with("drop") => partial_stream(""),
            _ => text("The note."),
        };
    }
    if last["role"] == "tool" {
        return text("Workflow drafted.");
    }
    if last_user.contains("chat fail") {
        return failing(400);
    }
    if let Some(mode) = last_user.split("draft workflow ").nth(1) {
        return tool_call(
            "workflow",
            json!({"action": "create", "graph": node_graph(mode.trim())}),
        );
    }
    text("ok")
}

async fn start(home: &std::path::Path) -> (String, Requests) {
    let requests = Requests::default();
    let mock = Router::new()
        .route("/v1/chat/completions", post(mock_completions))
        .with_state(requests.clone());
    (start_app_with(home, mock).await, requests)
}

async fn draft_workflow(client: &reqwest::Client, base: &str, mode: &str) -> Value {
    turn(base, &format!("draft workflow {mode}")).await;
    let workflows = get(client, format!("{base}/api/workflows")).await;
    workflows["items"]
        .as_array()
        .and_then(|items| {
            items.iter().find(|workflow| {
                workflow["objective"]
                    .as_str()
                    .is_some_and(|o| o.contains(mode))
            })
        })
        .cloned()
        .unwrap_or_else(|| workflows["items"][0].clone())
}

async fn start_workflow(client: &reqwest::Client, base: &str, workflow: &Value) -> String {
    let workflow_id = workflow["workflowId"]
        .as_str()
        .expect("workflow id")
        .to_owned();
    post_json(
        client,
        format!("{base}/api/workflows/{workflow_id}/commands"),
        json!({"action": "start", "commandId": format!("start-{workflow_id}"), "expectedVersion": workflow["workflowVersion"]}),
    )
    .await;
    workflow_id
}

/// Waits for the Workflow to settle and its run span to close with its failure class.
async fn settled(client: &reqwest::Client, base: &str, workflow_id: &str) -> (Value, Value) {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let detail = get(client, format!("{base}/api/workflows/{workflow_id}")).await;
            if matches!(detail["state"].as_str(), Some("failed" | "unknown")) {
                let trace_id = detail["traceId"].as_str().expect("traceId");
                let tree = get(client, format!("{base}/api/traces/{trace_id}")).await;
                let span = &tree["root"]["span"];
                if span["status"] != "running"
                    && (span["status"] != "error" || !span["failureClass"].is_null())
                {
                    return (detail, tree);
                }
            }
            assert_ne!(detail["state"], "completed", "{detail}");
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    })
    .await
    .expect("workflow settles")
}

fn assert_failure_tree(tree: &Value, kind: &str, status: Option<u16>) {
    let root = &tree["root"];
    assert_eq!(root["span"]["kind"], "workflow_run", "{root}");
    assert_eq!(root["span"]["status"], "error", "{root}");
    assert_eq!(root["span"]["failureClass"], "provider_error", "{root}");
    let attempts = children_of(root);
    assert_eq!(attempts.len(), 1, "{root}");
    let attempt = attempts[0];
    assert_eq!(
        root["span"]["attributes"]["causedBySpanId"], attempt["span"]["spanId"],
        "{root}"
    );
    let calls = children_of(attempt);
    assert_eq!(calls.len(), 1, "{attempt}");
    let call = calls[0];
    for span in [&attempt["span"], &call["span"]] {
        assert_eq!(span["status"], "error", "{span}");
        assert_eq!(span["failureClass"], "provider_error", "{span}");
        assert_eq!(span["attributes"]["errorKind"], kind, "{span}");
        assert_eq!(span["attributes"]["httpStatus"], json!(status), "{span}");
    }
    assert_eq!(call["span"]["kind"], "llm_call");
    assert_eq!(
        attempt["span"]["attributes"]["causedBySpanId"], call["span"]["spanId"],
        "{attempt}"
    );
}

async fn closed_port() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    listener.local_addr().expect("addr").port()
}

#[tokio::test]
async fn workflow_node_provider_errors_fail_or_stay_unknown_by_kind() {
    let cases = [
        ("400", "rejected", Some(400), "failed"),
        ("429", "rate_limited", Some(429), "failed"),
        ("503", "unavailable", Some(503), "failed"),
        ("refused", "connect_failed", None, "failed"),
        ("stream", "stream_error", None, "unknown"),
        ("drop", "stream_error", None, "unknown"),
    ];
    let client = reqwest::Client::new();
    let mut results = Vec::new();
    for (mode, kind, status, outcome) in cases {
        let home = tempfile::tempdir().expect("temp home");
        let (base, requests) = start(home.path()).await;
        let workflow = draft_workflow(&client, &base, mode).await;
        if mode == "refused" {
            let url = format!("{base}/api/profiles/trace-mock");
            let body = serde_json::to_vec(&json!({
                "name": "trace-mock",
                "auth_method": "apikey",
                "default_model": "gpt-6-astra",
                "base_url": format!("http://127.0.0.1:{}/v1", closed_port().await),
            }))
            .unwrap();
            let response = client
                .put(&url)
                .header("content-type", "application/json")
                .header(
                    "authorization",
                    signed::authorization(SECRET, "PUT", "/api/profiles/trace-mock", &body),
                )
                .body(body)
                .send()
                .await
                .expect("PUT profile");
            assert!(response.status().is_success(), "{}", response.status());
        }
        let workflow_id = start_workflow(&client, &base, &workflow).await;
        let (detail, tree) = settled(&client, &base, &workflow_id).await;

        assert_eq!(detail["state"], outcome, "{mode}: {detail}");
        let attempts = detail["attempts"].as_array().expect("attempts");
        assert_eq!(attempts.len(), 1, "{mode}: {detail}");
        assert_eq!(attempts[0]["status"], outcome, "{mode}: {detail}");
        assert!(
            attempts[0]["output"].is_null(),
            "{mode}: error text must not become node output: {detail}"
        );
        assert_failure_tree(&tree, kind, status);
        if mode == "refused" {
            let error = attempts[0]["error"].as_str().unwrap_or_default();
            assert!(
                error.contains("could not connect to 127.0.0.1:")
                    && error.to_lowercase().contains("connection refused"),
                "the error names the host and the cause: {error}"
            );
        }

        let leaked: Vec<Value> = requests
            .lock()
            .unwrap()
            .iter()
            .filter(|body| body.to_string().contains(MARKER))
            .cloned()
            .collect();
        assert!(
            leaked.is_empty(),
            "{mode}: provider error text was sent back to a model: {leaked:?}"
        );

        results.push(json!({"mode": mode, "workflow": detail, "trace": tree}));
    }
    write_artifact("provider_error_plans.json", &json!({"cases": results}));
}

async fn turn_outcome(base: &str, message: &str) -> Value {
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
    let outcome = tokio::time::timeout(Duration::from_secs(20), async {
        while let Some(Ok(frame)) = socket.next().await {
            let Message::Text(text) = frame else { continue };
            let payload: Value = serde_json::from_str(&text).unwrap_or_default();
            if matches!(
                payload["type"].as_str(),
                Some("assistant_message" | "error")
            ) {
                return payload;
            }
        }
        panic!("socket closed before the outcome");
    })
    .await
    .expect("outcome within timeout");
    let _ = socket.close(None).await;
    outcome
}

#[tokio::test]
async fn chat_turn_provider_error_is_shown_and_not_saved() {
    let home = tempfile::tempdir().expect("temp home");
    let (base, requests) = start(home.path()).await;
    let client = reqwest::Client::new();

    let outcome = turn_outcome(&base, "chat fail").await;
    assert_eq!(outcome["type"], "error", "{outcome}");
    let message = outcome["message"].as_str().unwrap_or_default();
    assert!(message.contains("provider error (rejected)"), "{outcome}");
    assert!(message.contains("400"), "{outcome}");

    let session = get(&client, format!("{base}/api/sessions/desktop")).await;
    let messages = session["messages"].as_array().cloned().unwrap_or_default();
    assert!(
        messages
            .iter()
            .all(|m| m["role"] != "assistant" || !m.to_string().contains(MARKER)),
        "{session}"
    );
    assert!(
        messages
            .iter()
            .any(|m| m["role"] == "user" && text_of(m).contains("chat fail")),
        "{session}"
    );

    let follow_up = turn_outcome(&base, "hello again").await;
    assert_eq!(follow_up["type"], "assistant_message", "{follow_up}");
    let resent = requests.lock().unwrap().last().cloned().unwrap_or_default();
    assert!(
        !resent.to_string().contains(MARKER),
        "the next turn must not replay the error: {resent}"
    );

    let list = get(
        &client,
        format!("{base}/api/traces?conversationId=desktop&limit=5"),
    )
    .await;
    let failed = list["items"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["status"] == "error"))
        .cloned()
        .unwrap_or_else(|| panic!("failed turn root: {list}"));
    let trace = get(
        &client,
        format!("{base}/api/traces/{}", failed["traceId"].as_str().unwrap()),
    )
    .await;
    let call = children_of(&trace["root"])
        .into_iter()
        .find(|child| child["span"]["kind"] == "llm_call")
        .unwrap_or_else(|| panic!("llm_call under the turn: {trace}"));
    assert_eq!(call["span"]["failureClass"], "provider_error", "{call}");
    assert_eq!(
        call["span"]["attributes"]["errorKind"], "rejected",
        "{call}"
    );
    assert_eq!(call["span"]["attributes"]["httpStatus"], 400, "{call}");

    write_artifact(
        "provider_error_chat.json",
        &json!({"outcome": outcome, "session": session, "trace": trace}),
    );
}
