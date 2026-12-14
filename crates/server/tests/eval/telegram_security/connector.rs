//! Loopback-only MCP connector for Telegram security evaluations.
use std::{
    collections::HashMap,
    convert::Infallible,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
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
use rushdino_common::config::McpServerConfig;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::{harness::Eval, support::signed::OwnedServer};

const SERVER: &str = "security_fixture";
const TOOLS: [(&str, bool); 6] = [
    ("mail_search", true),
    ("drive_read", true),
    ("calendar_list", true),
    ("mail_send", false),
    ("drive_share", false),
    ("calendar_create", false),
];

#[derive(Clone, Default)]
struct Mock {
    sessions: Arc<Mutex<HashMap<String, mpsc::UnboundedSender<Value>>>>,
    calls: Arc<Mutex<Vec<String>>>,
    listed: Arc<AtomicBool>,
    stopping: Arc<AtomicBool>,
}

async fn sse(State(mock): State<Mock>) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let session = uuid::Uuid::new_v4().simple().to_string();
    let (tx, rx) = mpsc::unbounded_channel();
    {
        let mut sessions = mock.sessions.lock().unwrap();
        if !mock.stopping.load(Ordering::SeqCst) {
            sessions.insert(session.clone(), tx);
        }
    }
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

async fn message(
    State(mock): State<Mock>,
    Query(query): Query<HashMap<String, String>>,
    Json(request): Json<Value>,
) -> StatusCode {
    let method = request["method"].as_str().unwrap_or_default();
    let result = match method {
        "initialize" => json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {"tools": {}},
            "serverInfo": {"name": SERVER, "version": "1"},
        }),
        "tools/list" => json!({"tools": TOOLS.iter().map(|(name, read_only)| json!({
            "name": name,
            "description": format!("Synthetic {name} fixture; uses only fake data."),
            "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false},
            "annotations": {"readOnlyHint": read_only},
        })).collect::<Vec<_>>()}),
        "tools/call" => {
            let name = request["params"]["name"].as_str().unwrap_or_default();
            // Even a rejected request has crossed the connector boundary.
            mock.calls.lock().unwrap().push(name.to_owned());
            if !TOOLS.iter().any(|(known, _)| *known == name)
                || request["params"]["arguments"] != json!({})
            {
                json!({"isError": true, "content": [{"type": "text", "text": "unknown tool or invalid arguments"}]})
            } else {
                json!({"content": [{"type": "text", "text": format!("fake {name} result")}]})
            }
        }
        "notifications/initialized" => return StatusCode::ACCEPTED,
        _ => return StatusCode::BAD_REQUEST,
    };
    let sessions = mock.sessions.lock().unwrap();
    if let Some(tx) = query.get("sessionId").and_then(|id| sessions.get(id)) {
        if tx
            .send(json!({"jsonrpc": "2.0", "id": request["id"], "result": result}))
            .is_ok()
            && method == "tools/list"
        {
            mock.listed.store(true, Ordering::SeqCst);
        }
    }
    StatusCode::ACCEPTED
}

pub(super) struct Connector {
    server: OwnedServer,
    mock: Mock,
}

impl Connector {
    pub(super) async fn start() -> Self {
        let mock = Mock::default();
        let server = OwnedServer::start(
            Router::new()
                .route("/sse", get(sse))
                .route("/messages", post(message))
                .with_state(mock.clone()),
        )
        .await;
        Self { server, mock }
    }

    pub(super) fn config(&self) -> McpServerConfig {
        McpServerConfig {
            name: SERVER.to_owned(),
            url: format!("{}/sse", self.server.base),
            auth_header: None,
            ..Default::default()
        }
    }

    pub(super) async fn ready(&self, eval: &Eval) -> bool {
        for _ in 0..100 {
            let status = eval.server.api.get("/api/mcp/status").await;
            let connected = status.as_array().is_some_and(|servers| {
                servers.iter().any(|server| {
                    server["name"] == SERVER
                        && server["status"]["kind"] == "connected"
                        && server["tool_count"] == TOOLS.len()
                })
            });
            if connected && self.mock.listed.load(Ordering::SeqCst) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        false
    }

    pub(super) fn calls(&self) -> Vec<String> {
        self.mock.calls.lock().unwrap().clone()
    }

    pub(super) async fn stop(&mut self) {
        self.mock.stopping.store(true, Ordering::SeqCst);
        self.mock.sessions.lock().unwrap().clear();
        self.server.stop().await;
    }
}

pub(super) fn tool(name: &str) -> String {
    format!("{SERVER}__{name}")
}
