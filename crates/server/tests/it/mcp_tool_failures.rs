//! MCP tool calls that fail, against a mock MCP server (SSE + JSON-RPC).
//!
//! - HTTP 429 on `tools/call` reaches the model as `rate_limited` with a
//!   `Next:` line, and the tool is refused for the rest of the turn without
//!   reaching the server.
//! - A `tools/call` result with `isError: true` reaches the model as a tool
//!   error, not as a successful result.
//! - A good call in a later turn returns the server's text.
//!
//! Failure modes this guards:
//! - an MCP rate limit reads like any other error, so the model keeps calling it;
//! - an MCP error result is handed to the model as if the call succeeded;
//! - a failed call ends the turn instead of returning to the model.
//!
//! Writes `mcp_tool_failures.json` to `$CARGO_TARGET_TMPDIR`.
use std::{
    collections::HashMap,
    convert::Infallible,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::sse::{Event, Sse},
    routing::{get, post},
    Json, Router,
};
use futures::{Stream, StreamExt};
use rushdino_common::McpServerConfig;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::support::{
    server::write_artifact,
    signed::serve,
    tool_llm::{outside_body, ToolHarness},
};

const TOOL: &str = "probe__lookup";

#[derive(Clone, Default)]
struct McpMock {
    sessions: Arc<Mutex<HashMap<String, mpsc::UnboundedSender<Value>>>>,
    /// The `query` of every `tools/call`, in order.
    calls: Arc<Mutex<Vec<String>>>,
}

async fn mcp_sse(
    State(mock): State<McpMock>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let session = uuid::Uuid::new_v4().simple().to_string();
    let (tx, rx) = mpsc::unbounded_channel();
    mock.sessions.lock().unwrap().insert(session.clone(), tx);
    let endpoint = futures::stream::once(async move {
        Ok(Event::default()
            .event("endpoint")
            .data(format!("/messages?sessionId={session}")))
    });
    let replies = futures::stream::unfold(rx, |mut rx| async move {
        let reply: Value = rx.recv().await?;
        Some((
            Ok(Event::default().event("message").data(reply.to_string())),
            rx,
        ))
    });
    Sse::new(endpoint.chain(replies))
}

async fn mcp_message(
    State(mock): State<McpMock>,
    Query(query): Query<HashMap<String, String>>,
    Json(request): Json<Value>,
) -> StatusCode {
    let result = match request["method"].as_str() {
        Some("initialize") => json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "probe", "version": "1"},
        }),
        Some("tools/list") => json!({"tools": [{
            "name": "lookup",
            "description": "Look up a probe record.",
            "inputSchema": {"type": "object", "properties": {"query": {"type": "string"}}},
                    "annotations": {"readOnlyHint": true},
        }]}),
        Some("notifications/initialized") => return StatusCode::ACCEPTED,
        _ => {
            let asked = request["params"]["arguments"]["query"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            mock.calls.lock().unwrap().push(asked.clone());
            match asked.as_str() {
                "busy" => return StatusCode::TOO_MANY_REQUESTS,
                "broken" => json!({"isError": true,
                    "content": [{"type": "text", "text": "lookup failed: record locked"}]}),
                _ => json!({"content": [{"type": "text", "text": "probe record 7"}]}),
            }
        }
    };
    let sessions = mock.sessions.lock().unwrap();
    if let Some(tx) = query.get("sessionId").and_then(|id| sessions.get(id)) {
        let _ = tx.send(json!({"jsonrpc": "2.0", "id": request["id"], "result": result}));
    }
    StatusCode::ACCEPTED
}

fn lookup(query: &str) -> (&'static str, Value) {
    (TOOL, json!({"query": query}))
}

fn content(message: &Value) -> &str {
    message["content"].as_str().unwrap_or_default()
}

#[tokio::test]
async fn mcp_failures_reach_the_model_with_their_kind() {
    let home = tempfile::tempdir().expect("temp home");
    let mcp = McpMock::default();
    let base = serve(
        Router::new()
            .route("/sse", get(mcp_sse))
            .route("/messages", post(mcp_message))
            .with_state(mcp.clone()),
    )
    .await;
    let h = ToolHarness::start(home.path(), |config| {
        config.mcp_servers = vec![McpServerConfig {
            name: "probe".to_owned(),
            url: format!("{base}/sse"),
            auth_header: None,
            ..Default::default()
        }];
    })
    .await;
    let mut connected = false;
    for _ in 0..100 {
        let status = h.api.get("/api/mcp/status").await;
        if status[0]["status"]["kind"] == "connected" && status[0]["tool_count"] == 1 {
            connected = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(connected, "the MCP server never connected");

    let limited = h
        .steps("desktop", vec![vec![lookup("busy")], vec![lookup("again")]])
        .await;
    let first = content(&limited[0]);
    assert!(
        first.starts_with(&format!("[tool_error:{TOOL}] rate_limited: HTTP 429")),
        "{first}"
    );
    assert!(first.contains("\nNext: "), "{first}");
    let second = content(&limited[1]);
    assert_eq!(
        outside_body(second),
        "probe record 7",
        "transient rate_limited should not shut out the tool for the turn: {limited:?}"
    );
    assert_eq!(*mcp.calls.lock().unwrap(), ["busy", "again"]);

    let broken = h.tool("desktop", TOOL, json!({"query": "broken"})).await;
    assert!(
        broken.starts_with(&format!("[tool_error:{TOOL}]")),
        "{broken}"
    );
    assert!(broken.contains("lookup failed: record locked"), "{broken}");

    let good = h.tool("desktop", TOOL, json!({"query": "fine"})).await;
    // A connector's result is written outside the workspace; a failure is the server's own.
    assert_eq!(outside_body(&good), "probe record 7");
    assert_eq!(
        mcp.sessions.lock().unwrap().len(),
        1,
        "tool calls should reuse the persistent MCP SSE session"
    );

    write_artifact(
        "mcp_tool_failures.json",
        &json!({"rateLimited": limited, "errorResult": broken, "ok": good,
                "calls": *mcp.calls.lock().unwrap()}),
    );
}
