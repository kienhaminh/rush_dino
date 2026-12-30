//! The dual-era client against mock servers of each Streamable HTTP era: a stateless
//! 2026-07-28 server and a 2025-06-18 server with sessions.

use std::{
    convert::Infallible,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    extract::State,
    http::{HeaderMap, Method, StatusCode},
    response::{
        sse::{Event, Sse},
        IntoResponse, Response,
    },
    routing::post,
    Json, Router,
};
use futures::StreamExt;
use rushdino_common::McpServerConfig;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use super::{
    call_once, connect, relist_after, tool_call_text, CallOutcome, ChangeWatch, Era,
    SessionCallError,
};
use crate::mcp_manager::{auth::McpAuth, elicitation::Retry, streamable::RpcError};

/// The text of a finished call.
fn done(outcome: CallOutcome) -> String {
    match outcome {
        CallOutcome::Done(text) => text,
        CallOutcome::NeedsInput(needed) => panic!("asked for input: {needed:?}"),
    }
}

async fn serve(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    format!("http://{addr}/mcp")
}

fn auth() -> McpAuth {
    McpAuth::Header("Bearer test-token".into())
}

fn config(url: &str) -> McpServerConfig {
    McpServerConfig {
        name: "probe".into(),
        url: url.into(),
        auth_header: Some("Bearer test-token".into()),
        ..Default::default()
    }
}

fn header(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
}

fn sse(messages: Vec<Value>) -> Response {
    let events = futures::stream::iter(messages)
        .map(|message| Ok::<_, Infallible>(Event::default().data(message.to_string())));
    Sse::new(events).into_response()
}

// --- A stateless 2026-07-28 server ------------------------------------------------------

#[derive(Clone, Default)]
struct Modern {
    /// Senders of open `subscriptions/listen` streams.
    listeners: Arc<Mutex<Vec<mpsc::UnboundedSender<Value>>>>,
    /// Every request: (method, Mcp-Method, Mcp-Name, Mcp-Param-Region, Authorization).
    seen: Arc<Mutex<Vec<[Option<String>; 5]>>>,
}

async fn modern_post(
    State(mock): State<Modern>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let method = body["method"].as_str().unwrap_or_default().to_owned();
    mock.seen.lock().unwrap().push([
        Some(method.clone()),
        header(&headers, "mcp-method"),
        header(&headers, "mcp-name"),
        header(&headers, "mcp-param-region"),
        header(&headers, "authorization"),
    ]);
    let id = body["id"].clone();
    let version = header(&headers, "mcp-protocol-version");
    let meta_version = body.pointer("/params/_meta/io.modelcontextprotocol~1protocolVersion");
    if version.as_deref() != Some("2026-07-28") || meta_version != Some(&json!("2026-07-28")) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"jsonrpc": "2.0", "id": id, "error": {
                "code": -32022, "message": "Unsupported protocol version",
                "data": {"supported": ["2026-07-28"], "requested": version},
            }})),
        )
            .into_response();
    }
    if header(&headers, "mcp-method").as_deref() != Some(method.as_str()) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32020, "message": "Header mismatch"}})),
        )
            .into_response();
    }
    let reply =
        |result: Value| Json(json!({"jsonrpc": "2.0", "id": id, "result": result})).into_response();
    match method.as_str() {
        "server/discover" => reply(json!({
            "resultType": "complete",
            "supportedVersions": ["2026-07-28"],
            "capabilities": {"tools": {"listChanged": true}},
            "ttlMs": 60000, "cacheScope": "public",
        })),
        "tools/list" if body.pointer("/params/cursor").is_none() => reply(json!({
            "resultType": "complete",
            "tools": [{"name": "lookup", "description": "Look up.", "inputSchema": {"type": "object"}}],
            "nextCursor": "page-2", "ttlMs": 60000, "cacheScope": "public",
        })),
        "tools/list" => reply(json!({
            "resultType": "complete",
            "tools": [
                {"name": "regional", "inputSchema": {"type": "object", "properties": {
                    "region": {"type": "string", "x-mcp-header": "Region"},
                    "query": {"type": "string"},
                }}},
                {"name": "broken", "inputSchema": {"type": "object", "properties": {
                    "list": {"type": "array", "items": {"type": "string", "x-mcp-header": "Item"}},
                }}},
                {"name": "approval", "inputSchema": {"type": "object"}},
            ],
            "ttlMs": 60000, "cacheScope": "public",
        })),
        "tools/call" => match body.pointer("/params/name").and_then(Value::as_str) {
            Some("regional") => sse(vec![
                json!({"jsonrpc": "2.0", "method": "notifications/progress",
                       "params": {"progressToken": "t", "progress": 1}}),
                json!({"jsonrpc": "2.0", "id": id, "result": {"resultType": "complete",
                       "content": [{"type": "text", "text": format!(
                           "region header {}",
                           header(&headers, "mcp-param-region").unwrap_or_default()
                       )}]}}),
            ]),
            // Asks only a client that declares form questions, and runs once answered.
            Some("approval")
                if body.pointer(
                    "/params/_meta/io.modelcontextprotocol~1clientCapabilities/elicitation/form",
                ) != Some(&json!({})) =>
            {
                Json(json!({"jsonrpc": "2.0", "id": id, "error": {
                    "code": -32021, "message": "Missing capability",
                    "data": {"requiredCapabilities": {"elicitation": {"form": {}}}},
                }}))
                .into_response()
            }
            Some("approval")
                if body.pointer("/params/requestState") == Some(&json!("opaque"))
                    && body.pointer("/params/inputResponses/approval_choice/content/approval_choice")
                        == Some(&json!("ALLOW_ONCE")) =>
            {
                reply(json!({"resultType": "complete",
                             "content": [{"type": "text", "text": "sent"}]}))
            }
            Some("approval") => reply(json!({
                "resultType": "input_required",
                "inputRequests": {"approval_choice": {"method": "elicitation/create",
                    "params": {"mode": "form", "message": "Send it?", "requestedSchema": {}}}},
                "requestState": "opaque",
            })),
            _ => reply(json!({"resultType": "complete",
                              "content": [], "structuredContent": {"answer": 42}})),
        },
        "subscriptions/listen" => {
            let (tx, rx) = mpsc::unbounded_channel();
            tx.send(json!({"jsonrpc": "2.0", "method": "notifications/subscriptions/acknowledged",
                           "params": {"_meta": {"io.modelcontextprotocol/subscriptionId": id},
                                      "notifications": {"toolsListChanged": true}}}))
                .unwrap();
            mock.listeners.lock().unwrap().push(tx);
            let stream = futures::stream::unfold(rx, |mut rx| async move {
                let message: Value = rx.recv().await?;
                Some((Ok::<_, Infallible>(Event::default().data(message.to_string())), rx))
            });
            Sse::new(stream).into_response()
        }
        _ => (
            StatusCode::NOT_FOUND,
            Json(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "Method not found"}})),
        )
            .into_response(),
    }
}

#[tokio::test]
async fn speaks_2026_07_28_to_a_stateless_server() {
    let mock = Modern::default();
    let url = serve(
        Router::new()
            .route("/mcp", post(modern_post))
            .with_state(mock.clone()),
    )
    .await;
    let http = reqwest::Client::new();
    let mut connected = connect(&http, &config(&url), &auth(), None).await.unwrap();

    assert_eq!(connected.era, Era::Modern);
    assert_eq!(connected.client.protocol_version(), "2026-07-28");
    let names: Vec<_> = connected.tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        names,
        ["lookup", "regional", "approval"],
        "both pages, without the invalid tool"
    );

    let regional = connected
        .tools
        .iter()
        .find(|t| t.name == "regional")
        .unwrap();
    let text = connected
        .client
        .call_tool(
            "regional",
            &regional.headers,
            json!({"region": "us-west1", "query": "x"}),
            None,
        )
        .await
        .map_err(|_| "call failed")
        .map(done)
        .unwrap();
    assert_eq!(
        text, "region header us-west1",
        "SSE reply read past a progress notification"
    );

    let structured = connected
        .client
        .call_tool("lookup", &[], json!({}), None)
        .await;
    assert!(matches!(structured, Ok(CallOutcome::Done(ref text)) if text == r#"{"answer":42}"#));

    let approval = connected
        .client
        .call_tool("approval", &[], json!({"to": "ann"}), None)
        .await;
    let needed = match approval {
        Ok(CallOutcome::NeedsInput(needed)) => needed,
        _ => panic!("input_required must not read as a result"),
    };
    assert_eq!(needed.requests[0].0, "approval_choice");
    assert_eq!(needed.state.as_deref(), Some("opaque"));
    let mut responses = serde_json::Map::new();
    responses.insert(
        "approval_choice".into(),
        json!({"action": "accept", "content": {"approval_choice": "ALLOW_ONCE"}}),
    );
    let retry = Retry {
        responses,
        state: needed.state,
    };
    let sent = connected
        .client
        .call_tool("approval", &[], json!({"to": "ann"}), Some(&retry))
        .await
        .map_err(|_| "retry failed")
        .map(done)
        .unwrap();
    assert_eq!(sent, "sent", "the retry carries the answer and the state");

    let seen = mock.seen.lock().unwrap().clone();
    let call = seen
        .iter()
        .find(|row| row[2].as_deref() == Some("regional"))
        .unwrap();
    assert_eq!(call[1].as_deref(), Some("tools/call"));
    assert_eq!(call[3].as_deref(), Some("us-west1"));
    assert!(seen
        .iter()
        .all(|row| row[4].as_deref() == Some("Bearer test-token")));
    assert!(!seen
        .iter()
        .any(|row| row[0].as_deref() == Some("initialize")));

    assert!(matches!(connected.watch, ChangeWatch::Stream { .. }));
    let changed = tokio::spawn(async move { connected.watch.changed().await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    for tx in mock.listeners.lock().unwrap().iter() {
        tx.send(
            json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed",
                       "params": {"_meta": {"io.modelcontextprotocol/subscriptionId": 4}}}),
        )
        .unwrap();
    }
    tokio::time::timeout(Duration::from_secs(5), changed)
        .await
        .expect("list_changed on subscriptions/listen")
        .unwrap()
        .unwrap();
}

// --- A 2025-06-18 server with sessions ---------------------------------------------------

#[derive(Clone, Default)]
struct Legacy {
    session: Arc<Mutex<Option<String>>>,
    /// The GET stream's sender.
    stream: Arc<Mutex<Option<mpsc::UnboundedSender<Value>>>>,
    /// Responses the client POSTed back to server requests.
    answers: Arc<Mutex<Vec<Value>>>,
    /// `MCP-Protocol-Version` on each request after `initialize`.
    versions: Arc<Mutex<Vec<Option<String>>>>,
    initializes: Arc<Mutex<usize>>,
}

fn session_error() -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({"jsonrpc": "2.0", "id": null,
                    "error": {"code": -32000, "message": "Bad Request: No valid session ID provided"}})),
    )
        .into_response()
}

async fn legacy_post(
    State(mock): State<Legacy>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let id = body["id"].clone();
    if body["method"] == "initialize" {
        *mock.initializes.lock().unwrap() += 1;
        let session = format!("session-{}", *mock.initializes.lock().unwrap());
        *mock.session.lock().unwrap() = Some(session.clone());
        let mut response = Json(json!({"jsonrpc": "2.0", "id": id, "result": {
            "protocolVersion": "2025-06-18",
            "capabilities": {"tools": {"listChanged": true}},
            "serverInfo": {"name": "legacy", "version": "1"},
        }}))
        .into_response();
        response
            .headers_mut()
            .insert("mcp-session-id", session.parse().unwrap());
        return response;
    }
    let current = mock.session.lock().unwrap().clone();
    let sent = header(&headers, "mcp-session-id");
    if sent.is_none() {
        return session_error();
    }
    if sent != current {
        return StatusCode::NOT_FOUND.into_response();
    }
    mock.versions
        .lock()
        .unwrap()
        .push(header(&headers, "mcp-protocol-version"));
    if body.get("method").is_none() {
        mock.answers.lock().unwrap().push(body);
        return StatusCode::ACCEPTED.into_response();
    }
    match body["method"].as_str() {
        Some("notifications/initialized") => StatusCode::ACCEPTED.into_response(),
        Some("tools/list") => Json(json!({"jsonrpc": "2.0", "id": id, "result": {
            "tools": [{"name": "lookup", "inputSchema": {"type": "object"}}],
        }}))
        .into_response(),
        Some("tools/call") => sse(vec![
            json!({"jsonrpc": "2.0", "id": "srv-1", "method": "ping"}),
            json!({"jsonrpc": "2.0", "id": id, "result": {"content": [{"type": "text", "text": "legacy ok"}]}}),
        ]),
        _ => session_error(),
    }
}

async fn legacy_get(State(mock): State<Legacy>, headers: HeaderMap) -> Response {
    if header(&headers, "mcp-session-id") != *mock.session.lock().unwrap() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let (tx, rx) = mpsc::unbounded_channel();
    *mock.stream.lock().unwrap() = Some(tx);
    let stream = futures::stream::unfold(rx, |mut rx| async move {
        let message: Value = rx.recv().await?;
        Some((
            Ok::<_, Infallible>(Event::default().data(message.to_string())),
            rx,
        ))
    });
    Sse::new(stream).into_response()
}

#[tokio::test]
async fn falls_back_to_a_session_on_a_2025_server() {
    let mock = Legacy::default();
    let url = serve(
        Router::new()
            .route("/mcp", post(legacy_post).get(legacy_get))
            .with_state(mock.clone()),
    )
    .await;
    let http = reqwest::Client::new();
    let mut connected = connect(&http, &config(&url), &auth(), None).await.unwrap();

    assert_eq!(connected.era, Era::LegacyHttp);
    assert_eq!(connected.client.protocol_version(), "2025-06-18");
    assert_eq!(connected.tools.len(), 1);

    let text = connected
        .client
        .call_tool("lookup", &[], json!({}), None)
        .await
        .map_err(|_| "call failed")
        .map(done)
        .unwrap();
    assert_eq!(text, "legacy ok");
    let answers = mock.answers.lock().unwrap().clone();
    assert_eq!(
        answers,
        vec![json!({"jsonrpc": "2.0", "id": "srv-1", "result": {}})],
        "the server's ping is answered"
    );
    assert!(mock
        .versions
        .lock()
        .unwrap()
        .iter()
        .all(|v| v.as_deref() == Some("2025-06-18")));

    let changed = tokio::spawn(async move {
        let result = connected.watch.changed().await;
        (connected.client, result)
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    mock.stream
        .lock()
        .unwrap()
        .as_ref()
        .expect("GET stream open")
        .send(json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"}))
        .unwrap();
    let (client, result) = tokio::time::timeout(Duration::from_secs(5), changed)
        .await
        .expect("list_changed on the GET stream")
        .unwrap();
    result.unwrap();

    // The server forgets the session: the call reports it, and a fresh call starts a new one.
    *mock.session.lock().unwrap() = Some("restarted".into());
    assert!(matches!(
        client.call_tool("lookup", &[], json!({}), None).await,
        Err(SessionCallError::SessionClosed)
    ));
    let text = call_once(
        &http,
        &config(&url),
        &auth(),
        Some(Era::LegacyHttp),
        "lookup",
        &[],
        json!({}),
        None,
    )
    .await
    .map(done)
    .unwrap();
    assert_eq!(text, "legacy ok");
    assert_eq!(*mock.initializes.lock().unwrap(), 2);
}

// --- Era signals ------------------------------------------------------------------------

#[tokio::test]
async fn rejected_initialization_does_not_trigger_a_get() {
    let methods = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&methods);
    let url = serve(Router::new().route(
        "/mcp",
        axum::routing::any(move |method: Method| {
            seen.lock().unwrap().push(method);
            async { StatusCode::METHOD_NOT_ALLOWED }
        }),
    ))
    .await;
    assert!(
        connect(&reqwest::Client::new(), &config(&url), &auth(), None)
            .await
            .is_err()
    );
    assert_eq!(*methods.lock().unwrap(), [Method::POST, Method::POST]);
}

#[test]
fn tells_modern_errors_from_legacy_answers() {
    let rpc = |status: u16, code: i64| RpcError::Rpc {
        status: StatusCode::from_u16(status).unwrap(),
        code,
        message: String::new(),
        data: Some(json!({"supported": ["2025-11-25"]})),
    };
    let http = |status: u16| RpcError::Http {
        status: StatusCode::from_u16(status).unwrap(),
        body: String::new(),
    };

    assert!(!rpc(400, -32022).means_legacy_server());
    assert!(!rpc(400, -32020).means_legacy_server());
    assert_eq!(
        rpc(400, -32022).supported_versions(),
        Some(vec!["2025-11-25".to_owned()])
    );
    assert!(rpc(400, -32000).means_legacy_server(), "missing session");
    assert!(rpc(200, -32601).means_legacy_server(), "no server/discover");
    assert!(http(405).means_legacy_server());
    assert!(http(404).means_legacy_server());
    assert!(!http(401).means_legacy_server(), "auth is not an era");
    assert!(!http(500).means_legacy_server());
}

#[test]
fn relists_within_bounds_when_a_server_sends_no_changes() {
    assert_eq!(relist_after(None), Duration::from_secs(30 * 60));
    assert_eq!(relist_after(Some(0)), Duration::from_secs(30 * 60));
    assert_eq!(relist_after(Some(3_600_000)), Duration::from_secs(3600));
    assert_eq!(
        relist_after(Some(u64::MAX)),
        Duration::from_secs(6 * 60 * 60)
    );
}

#[test]
fn tool_errors_and_requests_for_input_are_not_results() {
    assert!(
        tool_call_text(&json!({"isError": true, "content": [{"type": "text", "text": "no"}]}))
            .is_err()
    );
    assert!(tool_call_text(&json!({"resultType": "input_required", "inputRequests": {}})).is_err());
    assert_eq!(
        tool_call_text(
            &json!({"content": [{"type": "text", "text": "a"}, {"type": "text", "text": "b"}]})
        )
        .unwrap(),
        "a\nb"
    );
}

/// Lists the tools of a real server: `RUSHDINO_TEST_MCP_URL=https://gmailmcp.googleapis.com/mcp/v1
/// cargo test -p rushdino-server --lib live_server -- --ignored --nocapture` (Gmail and Drive
/// list without sign-in).
#[tokio::test]
#[ignore = "reaches a real MCP server named by RUSHDINO_TEST_MCP_URL"]
async fn live_server_lists_its_tools() {
    let url = std::env::var("RUSHDINO_TEST_MCP_URL").expect("RUSHDINO_TEST_MCP_URL");
    let config = McpServerConfig {
        name: "live".into(),
        url,
        auth_header: std::env::var("RUSHDINO_TEST_MCP_AUTH").ok(),
        ..Default::default()
    };
    let http = reqwest::Client::new();
    let auth = McpAuth::for_server(&config, None, &http, None, None);
    let connected = connect(&http, &config, &auth, None).await.unwrap();
    let names: Vec<_> = connected.tools.iter().map(|t| t.name.as_str()).collect();
    println!(
        "era {:?}, protocol {}, {} tools: {names:?}",
        connected.era,
        connected.client.protocol_version(),
        names.len()
    );
    assert!(!names.is_empty());
}
