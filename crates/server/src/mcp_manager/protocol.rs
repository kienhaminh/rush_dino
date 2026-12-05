use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use serde_json::{json, Value};
use tokio::sync::oneshot;
use tracing::debug;

use rushdino_common::{AppError, McpServerConfig, ProviderFailure};

use super::sse::SseReader;

const MCP_CALL_TIMEOUT: Duration = Duration::from_secs(60);
const MCP_POST_TIMEOUT: Duration = Duration::from_secs(30);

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
            id,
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

/// A single tool discovered from a remote MCP server.
#[derive(Clone)]
pub(super) struct McpDiscoveredTool {
    pub(super) name: String,
    pub(super) description: String,
    /// JSON Schema for the tool parameters.
    pub(super) parameters: Value,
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

/// POST a JSON-RPC request to `endpoint`.
async fn post_jsonrpc(
    client: &reqwest::Client,
    endpoint: &str,
    auth_header: Option<&str>,
    id: u64,
    method: &str,
    params: Value,
) -> anyhow::Result<()> {
    let body = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    });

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

/// A non-success MCP response as a typed failure, so tool errors carry its kind.
async fn http_failure(resp: reqwest::Response) -> anyhow::Error {
    let status = resp.status();
    let body: String = tokio::time::timeout(Duration::from_secs(10), resp.text())
        .await
        .ok()
        .and_then(|res| res.ok())
        .unwrap_or_default()
        .chars()
        .take(300)
        .collect();
    anyhow::Error::new(AppError::ProviderFailed(ProviderFailure::http(
        status, &body,
    )))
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
        1,
        "initialize",
        json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": { "name": "rushdino", "version": "0.1" }
        }),
    )
    .await?;
    sse.wait_for_id(1).await?;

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

    // Send tools/list
    post_jsonrpc(
        client,
        &message_endpoint,
        config.auth_header.as_deref(),
        2,
        "tools/list",
        json!({}),
    )
    .await?;

    // Wait for tools/list response (id=2)
    let tools_resp = sse.wait_for_id(2).await?;

    // Parse: {"result": {"tools": [{"name": "...", "description": "...", "inputSchema": {...}}]}}
    let tools_arr = tools_resp
        .get("result")
        .and_then(|r| r.get("tools"))
        .and_then(|t| t.as_array())
        .ok_or_else(|| anyhow::anyhow!("Unexpected tools/list response shape: {tools_resp}"))?;

    let tools = tools_arr
        .iter()
        .filter_map(|tool| {
            let name = tool.get("name")?.as_str()?.to_owned();
            let description = tool
                .get("description")
                .and_then(|d| d.as_str())
                .unwrap_or("")
                .to_owned();
            // MCP uses `inputSchema` for the JSON Schema
            let parameters = tool
                .get("inputSchema")
                .cloned()
                .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
            Some(McpDiscoveredTool {
                name,
                description,
                parameters,
            })
        })
        .collect();

    let session = McpSession::new(
        client.clone(),
        message_endpoint,
        config.auth_header.clone(),
        3,
    );
    Ok((tools, sse, session))
}

fn parse_tool_call_response(call_resp: Value) -> anyhow::Result<String> {
    if let Some(error) = call_resp.get("error") {
        return Err(anyhow::anyhow!("MCP JSON-RPC error: {error}"));
    }

    // Parse result: {"result": {"content": [{"type": "text", "text": "..."}]}}
    let content = call_resp
        .get("result")
        .and_then(|r| r.get("content"))
        .and_then(|c| c.as_array())
        .ok_or_else(|| anyhow::anyhow!("Unexpected tools/call response: {call_resp}"))?;

    let text = content
        .iter()
        .filter(|item| item.get("type").and_then(|t| t.as_str()) == Some("text"))
        .filter_map(|item| item.get("text").and_then(|t| t.as_str()))
        .collect::<Vec<_>>()
        .join("\n");

    if call_resp.pointer("/result/isError") == Some(&Value::Bool(true)) {
        return Err(anyhow::anyhow!("the MCP server reported an error: {text}"));
    }
    Ok(text)
}

/// Fallback: execute a single MCP tool call on a fresh SSE connection.
pub(super) async fn call_mcp_tool(
    client: &reqwest::Client,
    sse_url: &str,
    auth_header: Option<&str>,
    tool_name: &str,
    arguments: Value,
) -> anyhow::Result<String> {
    let (mut sse, message_endpoint) =
        connect_and_initialize(client, sse_url, auth_header).await?;

    // tools/call
    post_jsonrpc(
        client,
        &message_endpoint,
        auth_header,
        2,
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
