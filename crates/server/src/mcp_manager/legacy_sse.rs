//! The deprecated HTTP+SSE transport (MCP 2024-11-05): a GET stream that names a message
//! endpoint, JSON-RPC requests POSTed there, and every response delivered on the stream.

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};

use serde_json::{json, Value};
use tokio::sync::oneshot;
use tracing::debug;

use rushdino_common::{AppError, McpServerConfig};

use super::{
    client::{
        http_failure, parse_tools, tool_call_text, McpDiscoveredTool, CLIENT_NAME, MAX_LIST_PAGES,
        MCP_CALL_TIMEOUT, MCP_POST_TIMEOUT,
    },
    sse::SseReader,
};

/// The only version this transport was ever defined for.
const PROTOCOL_VERSION: &str = "2024-11-05";

pub(super) enum SessionCallError {
    SessionClosed,
    Other(anyhow::Error),
}

enum PendingError {
    SessionClosed,
}

type PendingResult = std::result::Result<Value, PendingError>;

struct PendingGuard {
    id: u64,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<PendingResult>>>>,
}

impl Drop for PendingGuard {
    fn drop(&mut self) {
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.id);
    }
}

pub(super) struct McpSession {
    client: reqwest::Client,
    message_endpoint: String,
    auth_header: Option<String>,
    next_id: AtomicU64,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<PendingResult>>>>,
}

impl McpSession {
    pub(super) fn new(
        client: reqwest::Client,
        message_endpoint: String,
        auth_header: Option<String>,
        next_id: u64,
    ) -> Arc<Self> {
        Arc::new(Self {
            client,
            message_endpoint,
            auth_header,
            next_id: AtomicU64::new(next_id),
            pending: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub(super) async fn call_tool(
        &self,
        tool_name: &str,
        arguments: Value,
    ) -> std::result::Result<String, SessionCallError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, tx);
        let _guard = PendingGuard {
            id,
            pending: Arc::clone(&self.pending),
        };

        if let Err(err) = post_jsonrpc(
            &self.client,
            &self.message_endpoint,
            self.auth_header.as_deref(),
            Some(id),
            "tools/call",
            json!({ "name": tool_name, "arguments": arguments }),
        )
        .await
        {
            return Err(SessionCallError::Other(err));
        }

        let call_resp = match tokio::time::timeout(MCP_CALL_TIMEOUT, rx).await {
            Ok(Ok(Ok(resp))) => resp,
            Ok(Ok(Err(PendingError::SessionClosed))) => {
                return Err(SessionCallError::SessionClosed);
            }
            Ok(Err(_)) => return Err(SessionCallError::SessionClosed),
            Err(_) => {
                return Err(SessionCallError::Other(anyhow::anyhow!(
                    "MCP tool call '{tool_name}' timed out after {}s",
                    MCP_CALL_TIMEOUT.as_secs()
                )));
            }
        };

        parse_tool_call_response(call_resp).map_err(SessionCallError::Other)
    }

    pub(super) fn resolve_pending(&self, id: u64, response: Value) {
        if let Some(tx) = self
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&id)
        {
            let _ = tx.send(Ok(response));
        }
    }

    pub(super) fn fail_all_pending(&self, _reason: &str) {
        let drained: Vec<_> = self
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain()
            .map(|(_, tx)| tx)
            .collect();
        for tx in drained {
            let _ = tx.send(Err(PendingError::SessionClosed));
        }
    }
}

/// Given the SSE URL and the endpoint path/URL returned in the `endpoint` event,
/// resolve the full message endpoint URL via [`url::Url::join`].
fn resolve_message_endpoint(sse_url: &str, path: &str) -> String {
    if let Ok(base) = url::Url::parse(sse_url) {
        if let Ok(joined) = base.join(path) {
            return joined.to_string();
        }
    }
    format!("{}{}", sse_url.trim_end_matches("/sse"), path)
}

/// POST a JSON-RPC message to `endpoint`; `id: None` sends a notification.
async fn post_jsonrpc(
    client: &reqwest::Client,
    endpoint: &str,
    auth_header: Option<&str>,
    id: Option<u64>,
    method: &str,
    params: Value,
) -> anyhow::Result<()> {
    let mut body = json!({
        "jsonrpc": "2.0",
        "method": method,
        "params": params,
    });
    if let Some(id) = id {
        body["id"] = json!(id);
    }

    let mut req = client.post(endpoint).timeout(MCP_POST_TIMEOUT).json(&body);
    if let Some(auth) = auth_header {
        req = req.header(reqwest::header::AUTHORIZATION, auth);
    }

    let resp = req.send().await?;
    if !resp.status().is_success() {
        return Err(http_failure(resp).await);
    }
    Ok(())
}

/// Opens an SSE stream, resolves its message endpoint, and completes the JSON-RPC `initialize`
/// handshake (request id 1).
async fn connect_and_initialize(
    client: &reqwest::Client,
    sse_url: &str,
    auth_header: Option<&str>,
) -> anyhow::Result<(SseReader, String)> {
    let (mut sse, message_path) = tokio::time::timeout(MCP_CALL_TIMEOUT, async {
        let mut req = client
            .get(sse_url)
            .header(reqwest::header::ACCEPT, "text/event-stream");
        if let Some(auth) = auth_header {
            req = req.header(reqwest::header::AUTHORIZATION, auth);
        }
        let resp = req.send().await?;
        if !resp.status().is_success() {
            return Err(http_failure(resp).await);
        }

        let mut sse = SseReader::new(resp.bytes_stream());
        let message_path = loop {
            match sse.next_event().await? {
                None => return Err(anyhow::anyhow!("SSE stream ended before endpoint event")),
                Some((evt, data)) if evt == "endpoint" => break data,
                Some((evt, _)) => {
                    debug!(event = %evt, "mcp: ignoring SSE event during handshake");
                }
            }
        };
        Ok((sse, message_path))
    })
    .await
    .map_err(|_| {
        anyhow::Error::new(AppError::Provider(format!(
            "MCP server SSE handshake timed out after {}s",
            MCP_CALL_TIMEOUT.as_secs()
        )))
    })??;

    let message_endpoint = resolve_message_endpoint(sse_url, &message_path);
    debug!(endpoint = %message_endpoint, "mcp: message endpoint resolved");

    post_jsonrpc(
        client,
        &message_endpoint,
        auth_header,
        Some(1),
        "initialize",
        json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": { "name": CLIENT_NAME, "version": env!("CARGO_PKG_VERSION") }
        }),
    )
    .await?;
    sse.wait_for_id(1).await?;
    post_jsonrpc(
        client,
        &message_endpoint,
        auth_header,
        None,
        "notifications/initialized",
        json!({}),
    )
    .await?;

    Ok((sse, message_endpoint))
}

/// Connect to an MCP server and discover its tools. Returns the open SSE reader
/// and persistent RPC session so the caller can dispatch tool calls and wait for
/// `notifications/tools/list_changed`.
pub(super) async fn discover_tools(
    client: &reqwest::Client,
    config: &McpServerConfig,
) -> anyhow::Result<(Vec<McpDiscoveredTool>, SseReader, Arc<McpSession>)> {
    let (mut sse, message_endpoint) =
        connect_and_initialize(client, &config.url, config.auth_header.as_deref()).await?;

    let mut listed = Vec::new();
    let mut cursor: Option<String> = None;
    let mut id = 2;
    for _ in 0..MAX_LIST_PAGES {
        let params = cursor.map_or_else(|| json!({}), |cursor| json!({ "cursor": cursor }));
        post_jsonrpc(
            client,
            &message_endpoint,
            config.auth_header.as_deref(),
            Some(id),
            "tools/list",
            params,
        )
        .await?;
        let page = sse.wait_for_id(id).await?;
        id += 1;
        if let Some(error) = page.get("error") {
            return Err(anyhow::anyhow!("MCP JSON-RPC error: {error}"));
        }
        let result = page.get("result").cloned().unwrap_or(Value::Null);
        let tools = result
            .get("tools")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow::anyhow!("Unexpected tools/list response shape: {page}"))?;
        listed.extend(tools.iter().cloned());
        cursor = result
            .get("nextCursor")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }

    let session = McpSession::new(
        client.clone(),
        message_endpoint,
        config.auth_header.clone(),
        id,
    );
    Ok((parse_tools(&config.name, &listed, false), sse, session))
}

fn parse_tool_call_response(call_resp: Value) -> anyhow::Result<String> {
    if let Some(error) = call_resp.get("error") {
        return Err(anyhow::anyhow!("MCP JSON-RPC error: {error}"));
    }
    let result = call_resp
        .get("result")
        .ok_or_else(|| anyhow::anyhow!("Unexpected tools/call response: {call_resp}"))?;
    tool_call_text(result)
}

/// Fallback: execute a single MCP tool call on a fresh SSE connection.
pub(super) async fn call_mcp_tool(
    client: &reqwest::Client,
    sse_url: &str,
    auth_header: Option<&str>,
    tool_name: &str,
    arguments: Value,
) -> anyhow::Result<String> {
    let (mut sse, message_endpoint) = connect_and_initialize(client, sse_url, auth_header).await?;

    // tools/call
    post_jsonrpc(
        client,
        &message_endpoint,
        auth_header,
        Some(2),
        "tools/call",
        json!({ "name": tool_name, "arguments": arguments }),
    )
    .await?;

    let call_resp = sse.wait_for_id(2).await?;
    parse_tool_call_response(call_resp)
}

#[cfg(test)]
mod tests {
    use super::resolve_message_endpoint;

    #[test]
    fn resolves_relative_and_full_message_endpoints_via_url_join() {
        assert_eq!(
            resolve_message_endpoint("http://localhost:3100/sse", "/messages?sessionId=abc"),
            "http://localhost:3100/messages?sessionId=abc"
        );
        assert_eq!(
            resolve_message_endpoint("http://localhost:3100/v1/sse", "messages?sessionId=abc"),
            "http://localhost:3100/v1/messages?sessionId=abc"
        );
        assert_eq!(
            resolve_message_endpoint(
                "http://localhost:3100/sse",
                "https://rpc.example.com/custom?id=9"
            ),
            "https://rpc.example.com/custom?id=9"
        );
    }
}
