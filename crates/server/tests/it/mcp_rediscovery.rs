//! MCP tool-set changes are picked up without a config change or restart.
//! A mock MCP server (SSE + JSON-RPC) keeps its sessions open and can send
//! `notifications/tools/list_changed` or go down; a mock provider records turns:
//! - added tools can be discovered and loaded live;
//! - a notification with an unchanged set keeps the loaded `tools` bytes;
//! - a removed tool leaves `tools` and `/api/system/tools`;
//! - a server that goes down reports an error and keeps its last set.
//!
//! Writes the timeline to `$CARGO_TARGET_TMPDIR/mcp_rediscovery.json`.
//!
//! Failure modes this guards:
//! - discovery runs only at startup and on config changes;
//! - removed tools stay advertised;
//! - an unreachable server drops its last known tools.
use crate::support;
use crate::support::text_of;
use crate::support::{signed, signed::serve};

use std::{
    collections::HashMap,
    convert::Infallible,
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::{
        sse::{Event, Sse},
        IntoResponse, Response,
    },
    routing::{get, post},
    Json, Router,
};
use futures::StreamExt;
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig, McpServerConfig,
};
use serde_json::{json, Value};
use tokio::sync::mpsc;

const SECRET: &str = "mcp-rediscovery-operator-secret";

#[derive(Clone, Default)]
struct McpMock {
    tools: Arc<Mutex<Vec<Value>>>,
    sessions: Arc<Mutex<HashMap<String, mpsc::UnboundedSender<Value>>>>,
    lists: Arc<AtomicUsize>,
    down: Arc<AtomicBool>,
}

impl McpMock {
    fn set_tools(&self, names: &[&str]) {
        *self.tools.lock().unwrap() = names
            .iter()
            .map(|name| {
                json!({
                    "name": name,
                    "description": format!("Probe {name}."),
                    "inputSchema": {"type": "object", "properties": {"query": {"type": "string"}}},
                    "annotations": {"readOnlyHint": true},
                })
            })
            .collect();
    }

    fn notify_list_changed(&self) {
        for tx in self.sessions.lock().unwrap().values() {
            let _ =
                tx.send(json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"}));
        }
    }

    fn go_down(&self) {
        self.down.store(true, Ordering::SeqCst);
        self.sessions.lock().unwrap().clear();
    }
}

async fn mcp_sse(State(mock): State<McpMock>) -> Response {
    if mock.down.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let session = uuid::Uuid::new_v4().simple().to_string();
    let (tx, rx) = mpsc::unbounded_channel();
    mock.sessions.lock().unwrap().insert(session.clone(), tx);
    let endpoint = futures::stream::once(async move {
        Ok::<_, Infallible>(
            Event::default()
                .event("endpoint")
                .data(format!("/messages?sessionId={session}")),
        )
    });
    let messages = futures::stream::unfold(rx, |mut rx| async move {
        let message: Value = rx.recv().await?;
        Some((
            Ok(Event::default().event("message").data(message.to_string())),
            rx,
        ))
    });
    Sse::new(endpoint.chain(messages)).into_response()
}

async fn mcp_message(
    State(mock): State<McpMock>,
    Query(query): Query<HashMap<String, String>>,
    Json(request): Json<Value>,
) -> StatusCode {
    let result = match request["method"].as_str() {
        Some("initialize") => json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {"tools": {"listChanged": true}},
            "serverInfo": {"name": "probe", "version": "1"},
        }),
        Some("tools/list") => {
            mock.lists.fetch_add(1, Ordering::SeqCst);
            json!({"tools": mock.tools.lock().unwrap().clone()})
        }
        Some("notifications/initialized") => return StatusCode::ACCEPTED,
        _ => json!({"content": [{"type": "text", "text": "ok"}]}),
    };
    let sessions = mock.sessions.lock().unwrap();
    if let Some(tx) = query.get("sessionId").and_then(|id| sessions.get(id)) {
        let _ = tx.send(json!({"jsonrpc": "2.0", "id": request["id"], "result": result}));
    }
    StatusCode::ACCEPTED
}

#[derive(Clone, Default)]
struct ProviderMock {
    requests: Arc<Mutex<Vec<Value>>>,
}

async fn completions(State(mock): State<ProviderMock>, Json(body): Json<Value>) -> String {
    let messages = body["messages"].as_array().expect("messages");
    let user = messages
        .iter()
        .rposition(|message| message["role"] == "user")
        .expect("user message");
    let loaded = messages[user + 1..].iter().any(|message| {
        message["tool_calls"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|call| call["function"]["name"] == "tool_search")
    });
    mock.requests.lock().unwrap().push(body.clone());
    if !loaded {
        let user_text = text_of(&messages[user]);
        let query = if user_text.ends_with("first") || user_text.ends_with("removed lookup") {
            "probe__lookup"
        } else {
            "probe__search"
        };
        let delta = json!({
            "id": "search", "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"tool_calls": [{
                "index": 0, "id": format!("call_discovery_{}", uuid::Uuid::new_v4()), "type": "function",
                "function": {"name": "tool_search", "arguments": json!({"query": query}).to_string()}
            }]}, "finish_reason": "tool_calls"}]
        });
        return format!("data: {delta}\n\ndata: [DONE]\n\n");
    }
    let delta = json!({
        "id": "x", "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": "Noted."}, "finish_reason": "stop"}],
    });
    let usage = json!({
        "id": "x", "object": "chat.completion.chunk", "choices": [],
        "usage": {"prompt_tokens": 100, "completion_tokens": 10, "total_tokens": 110},
    });
    format!("data: {delta}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

fn system_of(body: &Value) -> String {
    text_of(&body["messages"][0])
}

fn tool_names(body: &Value) -> Vec<String> {
    body["tools"]
        .as_array()
        .map(|tools| {
            tools
                .iter()
                .filter_map(|tool| tool["function"]["name"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

struct Harness {
    base: String,
    client: reqwest::Client,
    provider: ProviderMock,
}

impl Harness {
    async fn request(&self, method: reqwest::Method, path: &str) -> Value {
        let response = self
            .client
            .request(method.clone(), format!("{}{path}", self.base))
            .header(
                "authorization",
                signed::authorization(SECRET, method.as_str(), path, b""),
            )
            .send()
            .await
            .expect("request");
        let status = response.status();
        let body: Value = response.json().await.unwrap_or(Value::Null);
        assert!(status.is_success(), "{path}: {status} {body}");
        body
    }

    async fn wait_for_status(&self, kind: &str, count: usize) -> Value {
        for _ in 0..200 {
            let status = self.request(reqwest::Method::GET, "/api/mcp/status").await;
            if status[0]["status"]["kind"] == kind && status[0]["tool_count"] == count {
                return status[0].clone();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("MCP server never reported {kind} with {count} tools");
    }

    async fn registered_tools(&self) -> Vec<String> {
        self.request(reqwest::Method::GET, "/api/system/tools")
            .await["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
            .collect()
    }

    async fn turn(&self, message: &str) -> Value {
        let start = self.provider.requests.lock().unwrap().len();
        signed::Signed::new(self.base.clone(), SECRET)
            .turn("desktop", message)
            .await;
        let requests = self.provider.requests.lock().unwrap();
        let turn = &requests[start..];
        assert_eq!(
            turn.len(),
            2,
            "one discovery and one loaded request: {turn:?}"
        );
        assert!(
            tool_names(&turn[0])
                .iter()
                .all(|name| !name.starts_with("probe__")),
            "MCP schemas must be deferred: {turn:?}"
        );
        turn[1].clone()
    }
}

#[tokio::test]
async fn mcp_tool_set_changes_are_picked_up_live() {
    let home = tempfile::tempdir().expect("temp home");
    let mcp = McpMock::default();
    mcp.set_tools(&["lookup"]);
    let mcp_base = serve(
        Router::new()
            .route("/sse", get(mcp_sse))
            .route("/messages", post(mcp_message))
            .with_state(mcp.clone()),
    )
    .await;
    let provider = ProviderMock::default();
    let provider_base = serve(
        Router::new()
            .merge(crate::support::responses_mock::routes(post(completions)))
            .with_state(provider.clone()),
    )
    .await;

    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("create home");
    let mut config =
        AppConfig::load_from_path(&home.path().join("config.toml")).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "mcp-mock".to_owned(),
        name: "mcp-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("{provider_base}/v1")),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "mcp-mock".to_owned(),
        model: "gpt-6.2-astra".to_owned(),
    });
    config.mcp_servers = vec![McpServerConfig {
        name: "probe".to_owned(),
        url: format!("{mcp_base}/sse"),
        auth_header: None,
        ..Default::default()
    }];
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "mcp-mock".to_owned(),
        ProfileSecrets {
            access_token: Some("test-key".to_owned()),
            ..Default::default()
        },
    );
    let app = support::build_test_app(home.path(), config, credentials).await;
    let h = Harness {
        base: serve(app).await,
        client: reqwest::Client::new(),
        provider,
    };

    h.wait_for_status("connected", 1).await;
    let first = h.turn("first").await;
    assert_eq!(
        tool_names(&first)
            .iter()
            .filter(|n| n.starts_with("probe__"))
            .collect::<Vec<_>>(),
        ["probe__lookup"]
    );

    mcp.set_tools(&["lookup", "search"]);
    mcp.notify_list_changed();
    h.wait_for_status("connected", 2).await;
    let added = h.turn("after add").await;
    assert!(tool_names(&added).contains(&"probe__search".to_owned()));
    assert_eq!(
        system_of(&added),
        system_of(&first),
        "the prompt does not list tools; their schemas do"
    );

    let lists = mcp.lists.load(Ordering::SeqCst);
    mcp.notify_list_changed();
    for _ in 0..200 {
        if mcp.lists.load(Ordering::SeqCst) > lists {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        mcp.lists.load(Ordering::SeqCst) > lists,
        "list_changed did not trigger a rediscovery"
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    let unchanged = h.turn("after unchanged").await;
    assert_eq!(unchanged["tools"], added["tools"], "tools bytes changed");
    assert_eq!(
        system_of(&unchanged),
        system_of(&added),
        "system prompt changed when tools did not"
    );

    mcp.set_tools(&["search"]);
    mcp.notify_list_changed();
    h.wait_for_status("connected", 1).await;
    let removed = h.turn("after remove").await;
    assert!(!tool_names(&removed).contains(&"probe__lookup".to_owned()));
    let missing = h.turn("removed lookup").await;
    assert!(
        !tool_names(&missing).contains(&"probe__lookup".to_owned()),
        "a removed tool cannot be loaded by name"
    );
    let registered = h.registered_tools().await;
    assert!(
        !registered.contains(&"probe__lookup".to_owned())
            && registered.contains(&"probe__search".to_owned()),
        "{registered:?}"
    );

    mcp.go_down();
    let status = h.wait_for_status("error", 1).await;
    let down = h.turn("while down").await;
    assert_eq!(down["tools"], removed["tools"], "down server changed tools");

    let artifact = json!({
        "toolsAfterAdd": tool_names(&added),
        "toolsAfterRemove": tool_names(&removed),
        "statusWhileDown": status,
        "toolsListCalls": mcp.lists.load(Ordering::SeqCst),
    });
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("mcp_rediscovery.json");
    std::fs::write(&path, serde_json::to_string_pretty(&artifact).unwrap())
        .expect("write artifact");
}
