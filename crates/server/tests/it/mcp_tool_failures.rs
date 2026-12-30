//! MCP tool calls that fail, against a mock Streamable HTTP MCP server.
//!
//! - HTTP 429 on `tools/call` reaches the model as `rate_limited` with a
//!   `Next:` line and allows another call in the same turn.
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
use rushdino_common::McpServerConfig;
use serde_json::{json, Value};

use crate::support::{
    server::write_artifact,
    signed::serve,
    tool_llm::{outside_body, ToolHarness},
};

const TOOL: &str = "probe__lookup";

#[derive(Clone, Default)]
struct McpMock {
    discoveries: Arc<Mutex<usize>>,
    /// The `query` of every `tools/call`, in order.
    calls: Arc<Mutex<Vec<String>>>,
}

async fn mcp_message(State(mock): State<McpMock>, Json(request): Json<Value>) -> Response {
    let result = match request["method"].as_str() {
        Some("server/discover") => {
            *mock.discoveries.lock().unwrap() += 1;
            json!({"supportedVersions":["2026-07-28"],"capabilities":{"tools":{}}})
        }
        Some("tools/list") => json!({"tools": [{
            "name": "lookup",
            "description": "Look up a probe record.",
            "inputSchema": {"type": "object", "properties": {"query": {"type": "string"}}},
            "annotations": {"readOnlyHint": true},
        }]}),
        Some("tools/call") => {
            let asked = request["params"]["arguments"]["query"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            mock.calls.lock().unwrap().push(asked.clone());
            match asked.as_str() {
                "busy" => return StatusCode::TOO_MANY_REQUESTS.into_response(),
                "broken" => json!({"isError": true,
                    "content": [{"type": "text", "text": "lookup failed: record locked"}]}),
                _ => json!({"content": [{"type": "text", "text": "probe record 7"}]}),
            }
        }
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    Json(json!({"jsonrpc":"2.0","id":request["id"],"result":result})).into_response()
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
            .route("/mcp", post(mcp_message))
            .with_state(mcp.clone()),
    )
    .await;
    let h = ToolHarness::start(home.path(), |config| {
        config.mcp_servers = vec![McpServerConfig {
            name: "probe".to_owned(),
            url: format!("{base}/mcp"),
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
        *mcp.discoveries.lock().unwrap(),
        1,
        "tool calls should reuse the existing MCP client"
    );

    write_artifact(
        "mcp_tool_failures.json",
        &json!({"rateLimited": limited, "errorResult": broken, "ok": good,
                "calls": *mcp.calls.lock().unwrap()}),
    );
}
