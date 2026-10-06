//! MCP tools reach the provider, and an MCP tool-set change is an Epoch
//! boundary. A mock MCP server (SSE + JSON-RPC) and a mock OpenAI-compatible
//! provider record everything:
//! - the provider request lists the discovered MCP tool;
//! - turns with an unchanged MCP tool set keep `epochId` and byte-identical `tools`;
//! - after the MCP server adds a tool and is rediscovered, ordinary turns keep
//!   the bound `epochId`, prompt and `tools`; after reset, the new tool appears;
//! - `/api/system/tools` lists MCP tools, and a model call runs on the MCP server.
//!
//! Writes the timeline to `$CARGO_TARGET_TMPDIR/mcp_tools_epoch.json`.
//!
//! Failure modes this guards:
//! - MCP tools are registered for execution but never advertised to the model;
//! - the Epoch's tool digest ignores MCP tools, so a change never rebinds;
//! - `tools` and the L1 tooling section change on different turns;
//! - MCP tool order varies between requests and breaks the cache;
//! - MCP tools are advertised but cannot be executed or listed.
use crate::support;
use crate::support::{signed, signed::serve};

use std::{
    collections::HashMap,
    convert::Infallible,
    path::Path,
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
use futures::{SinkExt, Stream, StreamExt};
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

const SECRET: &str = "mcp-tools-epoch-operator-secret";

#[derive(Clone, Default)]
struct McpMock {
    tools: Arc<Mutex<Vec<Value>>>,
    sessions: Arc<Mutex<HashMap<String, mpsc::UnboundedSender<Value>>>>,
    calls: Arc<Mutex<Vec<Value>>>,
}

fn mcp_tool(name: &str, description: &str) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {"type": "object", "properties": {"query": {"type": "string"}}},
    })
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
        Some("tools/list") => json!({"tools": mock.tools.lock().unwrap().clone()}),
        _ => {
            mock.calls.lock().unwrap().push(request["params"].clone());
            json!({"content": [{"type": "text", "text": "probe record 7"}]})
        }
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
    let last = body["messages"]
        .as_array()
        .and_then(|messages| {
            messages
                .iter()
                .rev()
                .find(|message| !support::is_runtime_context(message))
        })
        .cloned()
        .unwrap_or_default();
    let wants_lookup = body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .any(|message| message["role"] == "user" && message["content"] == "use lookup");
    let discovered = last["tool_call_id"]
        .as_str()
        .is_some_and(|id| id.starts_with("call_discovery_"));
    let delta = if wants_lookup && discovered {
        json!({
            "id": "x", "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"tool_calls": [{
                "index": 0, "id": format!("call_lookup_{}", uuid::Uuid::new_v4()), "type": "function",
                "function": {"name": "probe__lookup", "arguments": "{\"query\":\"seven\"}"},
            }]}, "finish_reason": "tool_calls"}],
        })
    } else {
        mock.requests.lock().unwrap().push(body);
        json!({
            "id": "x", "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"content": "Noted."}, "finish_reason": "stop"}],
        })
    };
    let usage = json!({
        "id": "x", "object": "chat.completion.chunk", "choices": [],
        "usage": {"prompt_tokens": 100, "completion_tokens": 10, "total_tokens": 110},
    });
    format!("data: {delta}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

fn system_of(body: &Value) -> String {
    let first = &body["messages"][0];
    match &first["content"] {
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
    async fn request(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Value {
        let bytes = body
            .map(|body| serde_json::to_vec(&body).expect("serialize body"))
            .unwrap_or_default();
        let response = self
            .client
            .request(method.clone(), format!("{}{path}", self.base))
            .header("content-type", "application/json")
            .header(
                "authorization",
                signed::authorization(SECRET, method.as_str(), path, &bytes),
            )
            .body(bytes)
            .send()
            .await
            .expect("request");
        let status = response.status();
        let body: Value = response.json().await.unwrap_or(Value::Null);
        assert!(status.is_success(), "{path}: {status} {body}");
        body
    }

    async fn wait_for_mcp_tools(&self, count: usize) {
        for _ in 0..100 {
            let status = self
                .request(reqwest::Method::GET, "/api/mcp/status", None)
                .await;
            if status[0]["status"]["kind"] == "connected" && status[0]["tool_count"] == count {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("MCP server never reported {count} tools");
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
            .request(reqwest::Method::GET, "/api/conversations/desktop", None)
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

    async fn reset(&self) {
        self.request(
            reqwest::Method::POST,
            "/api/sessions/desktop/reset",
            Some(json!({})),
        )
        .await;
    }
}

#[tokio::test]
async fn mcp_tool_changes_cross_an_epoch_boundary() {
    let home = tempfile::tempdir().expect("temp home");
    let mcp = McpMock::default();
    mcp.tools
        .lock()
        .unwrap()
        .push(mcp_tool("lookup", "Look up a probe record."));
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

    h.wait_for_mcp_tools(1).await;
    let (first, epoch_one) = h.turn("first").await;
    assert!(
        tool_names(&first).contains(&"probe__lookup".to_owned()),
        "MCP tool not sent: {:?}",
        tool_names(&first)
    );
    let (second, epoch_two) = h.turn("second").await;
    assert_eq!(epoch_one, epoch_two, "epoch changed with no MCP change");
    assert_eq!(first["tools"], second["tools"], "tools array changed");
    assert_eq!(system_of(&first), system_of(&second));
    assert!(!system_of(&second).contains("probe__search"));

    mcp.tools
        .lock()
        .unwrap()
        .push(mcp_tool("search", "Search probe records."));
    h.request(
        reqwest::Method::PATCH,
        "/api/config",
        Some(json!({"mcp_servers": [{
            "name": "probe",
            "url": format!("{mcp_base}/sse"),
            "auth_header": "Bearer rediscover",
        }]})),
    )
    .await;
    h.wait_for_mcp_tools(2).await;

    let (third, epoch_three) = h.turn("third").await;
    assert_eq!(
        epoch_three, epoch_two,
        "MCP rediscovery refreshed a bound prompt before reset"
    );
    assert_eq!(system_of(&third), system_of(&second));

    h.reset().await;
    let (fourth, epoch_four) = h.turn("fourth").await;
    assert_ne!(
        epoch_four, epoch_three,
        "reset did not rebind the prompt after MCP rediscovery"
    );
    assert!(
        tool_names(&fourth).contains(&"probe__search".to_owned()),
        "new MCP tool not sent after reset: {:?}",
        tool_names(&fourth)
    );
    assert!(
        system_of(&fourth).contains("probe__search"),
        "L1 tooling section missed the new MCP tool"
    );
    let (fifth, epoch_five) = h.turn("fifth").await;
    assert_eq!(epoch_five, epoch_four, "epoch changed twice");
    assert_eq!(fourth["tools"], fifth["tools"]);

    let registered = h
        .request(reqwest::Method::GET, "/api/system/tools", None)
        .await;
    let listed: Vec<&str> = registered["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert!(
        listed.contains(&"probe__lookup") && listed.contains(&"probe__search"),
        "MCP tools missing from /api/system/tools: {listed:?}"
    );

    let (after_call, _) = h.turn("use lookup").await;
    let calls = mcp.calls.lock().unwrap().clone();
    assert_eq!(
        calls,
        vec![json!({"name": "lookup", "arguments": {"query": "seven"}})],
        "MCP tool was not executed"
    );
    let tool_result = after_call["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| {
            m["role"] == "tool"
                && m["tool_call_id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("call_lookup_"))
        })
        .map(|m| m["content"].to_string())
        .unwrap_or_default();
    assert!(
        tool_result.contains("probe record 7"),
        "MCP result did not reach the model: {tool_result}"
    );

    let artifact = json!({
        "toolsBeforeChange": tool_names(&first),
        "toolsWhileBound": tool_names(&third),
        "toolsAfterReset": tool_names(&fourth),
        "epochs": [epoch_one, epoch_two, epoch_three, epoch_four, epoch_five],
        "systemNamesNewTool": true,
        "mcpCalls": calls,
    });
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("mcp_tools_epoch.json");
    std::fs::write(&path, serde_json::to_string_pretty(&artifact).unwrap())
        .expect("write artifact");
}
