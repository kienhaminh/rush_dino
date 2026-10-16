//! MCP tool-set changes are picked up without a config change or restart.
//! A mock MCP server (SSE + JSON-RPC) keeps its sessions open and can send
//! `notifications/tools/list_changed` or go down; a mock provider records turns:
//! - added tools reach `tools` live while the prompt index waits for reset;
//! - a notification with an unchanged set keeps `epochId` and `tools` bytes;
//! - a removed tool leaves `tools` and `/api/system/tools`;
//! - a server that goes down reports an error and keeps its last set and Epoch.
//!
//! Writes the timeline to `$CARGO_TARGET_TMPDIR/mcp_rediscovery.json`.
//!
//! Failure modes this guards:
//! - discovery runs only at startup and on config changes;
//! - rediscovery rebinds the Epoch before a context boundary;
//! - removed tools stay advertised;
//! - an unreachable server drops its tools and changes the Epoch.
use crate::support;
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
use futures::{SinkExt, StreamExt};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig, McpServerConfig,
};
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
};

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
    if !tool_names(&body)
        .iter()
        .any(|name| name.starts_with("probe__"))
    {
        let delta = json!({
            "id": "search", "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"tool_calls": [{
                "index": 0, "id": format!("call_discovery_{}", uuid::Uuid::new_v4()), "type": "function",
                "function": {"name": "tool_search", "arguments": "{\"query\":\"probe\"}"}
            }]}, "finish_reason": "tool_calls"}]
        });
        return format!("data: {delta}\n\ndata: [DONE]\n\n");
    }
    mock.requests.lock().unwrap().push(body);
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
    match &body["messages"][0]["content"] {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect(),
        _ => String::new(),
    }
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

    async fn turn(&self, message: &str) -> (Value, String) {
        let ws_url = self.base.replacen("http://", "ws://", 1) + "/api/ws/chat";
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
        tokio::time::timeout(Duration::from_secs(20), async {
            while let Some(Ok(frame)) = socket.next().await {
                let Message::Text(text) = frame else { continue };
                let payload: Value = serde_json::from_str(&text).unwrap_or_default();
                match payload["type"].as_str() {
                    Some("assistant_message") => return,
                    Some("error") => panic!("chat {message:?} failed: {payload}"),
                    _ => {}
                }
            }
            panic!("socket closed before the reply");
        })
        .await
        .expect("reply within timeout");
        let _ = socket.close(None).await;
        let detail = self
            .request(reqwest::Method::GET, "/api/conversations/desktop")
            .await;
        let body = self
            .provider
            .requests
            .lock()
            .unwrap()
            .last()
            .cloned()
            .expect("a provider request");
        (
            body,
            detail["epochId"].as_str().expect("epochId").to_owned(),
        )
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
            .route("/v1/chat/completions", post(completions))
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
        auth_method: AuthMethod::ApiKey,
        default_model: "gpt-6-astra".to_owned(),
        base_url: Some(format!("{provider_base}/v1")),
    }];
    config.security.hmac_auth_enabled = true;
    config.mcp_servers = vec![McpServerConfig {
        name: "probe".to_owned(),
        url: format!("{mcp_base}/sse"),
        auth_header: None,
    }];
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "mcp-mock".to_owned(),
        ProfileSecrets {
            api_key: Some("test-key".to_owned()),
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
    let (first, epoch_one) = h.turn("first").await;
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
    let (added, epoch_added) = h.turn("after add").await;
    assert_eq!(
        epoch_added, epoch_one,
        "rediscovery changed the bound prompt"
    );
    assert!(tool_names(&added).contains(&"probe__search".to_owned()));
    assert_eq!(system_of(&added), system_of(&first));
    h.request(reqwest::Method::POST, "/api/sessions/desktop/reset")
        .await;
    let (refreshed, epoch_refreshed) = h.turn("after reset").await;
    assert_ne!(epoch_refreshed, epoch_added);
    assert!(system_of(&refreshed).contains("probe__search"));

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
    let (unchanged, epoch_unchanged) = h.turn("after unchanged").await;
    assert_eq!(epoch_unchanged, epoch_refreshed, "unchanged set rebound");
    assert_eq!(
        unchanged["tools"], refreshed["tools"],
        "tools bytes changed"
    );

    mcp.set_tools(&["search"]);
    mcp.notify_list_changed();
    h.wait_for_status("connected", 1).await;
    let (removed, epoch_removed) = h.turn("after remove").await;
    assert_eq!(
        epoch_removed, epoch_unchanged,
        "tool removal changed the bound prompt"
    );
    assert!(!tool_names(&removed).contains(&"probe__lookup".to_owned()));
    let registered = h.registered_tools().await;
    assert!(
        !registered.contains(&"probe__lookup".to_owned())
            && registered.contains(&"probe__search".to_owned()),
        "{registered:?}"
    );

    mcp.go_down();
    let status = h.wait_for_status("error", 1).await;
    let (down, epoch_down) = h.turn("while down").await;
    assert_eq!(epoch_down, epoch_removed, "an unreachable server rebound");
    assert_eq!(down["tools"], removed["tools"], "down server changed tools");

    let artifact = json!({
        "epochs": {
            "initial": epoch_one,
            "added": epoch_added,
            "reset": epoch_refreshed,
            "unchanged": epoch_unchanged,
            "removed": epoch_removed,
            "down": epoch_down,
        },
        "toolsAfterAdd": tool_names(&added),
        "toolsAfterRemove": tool_names(&removed),
        "statusWhileDown": status,
        "toolsListCalls": mcp.lists.load(Ordering::SeqCst),
    });
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("mcp_rediscovery.json");
    std::fs::write(&path, serde_json::to_string_pretty(&artifact).unwrap())
        .expect("write artifact");
}
