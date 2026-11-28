use serde_json::{json, Value};
use tracing::debug;

use rushdino_common::{AppError, McpServerConfig, ProviderFailure};

use super::sse::SseReader;

/// A single tool discovered from a remote MCP server.
#[derive(Clone)]
pub(super) struct McpDiscoveredTool {
    pub(super) name: String,
    pub(super) description: String,
    /// JSON Schema for the tool parameters.
    pub(super) parameters: Value,
}

/// Given the SSE URL and the path returned in the `endpoint` event,
/// build the full message endpoint URL.
///
/// Examples:
///   sse_url = "http://localhost:3100/sse"
///   path    = "/messages?sessionId=abc"
///   result  = "http://localhost:3100/messages?sessionId=abc"
fn resolve_message_endpoint(sse_url: &str, path: &str) -> String {
    // Extract scheme + host from the SSE URL
    if let Ok(parsed) = url::Url::parse(sse_url) {
        let base = format!(
            "{}://{}",
            parsed.scheme(),
            parsed.host_str().unwrap_or("localhost")
        );
        let port_part = parsed.port().map(|p| format!(":{p}")).unwrap_or_default();
        return format!("{}{}{}", base, port_part, path);
    }
    // Fallback: just concatenate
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

    let mut req = client.post(endpoint).json(&body);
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
    let body: String = resp
        .text()
        .await
        .unwrap_or_default()
        .chars()
        .take(300)
        .collect();
    anyhow::Error::new(AppError::ProviderFailed(ProviderFailure::http(
        status, &body,
    )))
}

/// Connect to an MCP server and discover its tools. Returns the open session
/// so the caller can wait for `notifications/tools/list_changed`.
pub(super) async fn discover_tools(
    client: &reqwest::Client,
    config: &McpServerConfig,
) -> anyhow::Result<(Vec<McpDiscoveredTool>, SseReader)> {
    // 1. Open the SSE stream
    let mut req = client
        .get(&config.url)
        .header(reqwest::header::ACCEPT, "text/event-stream");
    if let Some(auth) = &config.auth_header {
        req = req.header(reqwest::header::AUTHORIZATION, auth.as_str());
    }
    let resp = req.send().await?;
    if !resp.status().is_success() {
        return Err(anyhow::anyhow!(
            "SSE connect failed: HTTP {}",
            resp.status()
        ));
    }

    let mut sse = SseReader::new(resp.bytes_stream());

    // 2. Wait for the `endpoint` event which gives us the message channel path
    let message_path = loop {
        match sse.next_event().await? {
            None => return Err(anyhow::anyhow!("SSE stream ended before endpoint event")),
            Some((evt, data)) if evt == "endpoint" => break data,
            Some((evt, _)) => {
                debug!(event = %evt, "mcp: ignoring SSE event during handshake");
            }
        }
    };

    let message_endpoint = resolve_message_endpoint(&config.url, &message_path);
    debug!(endpoint = %message_endpoint, "mcp: message endpoint resolved");

    // 3. Send initialize
    post_jsonrpc(
        client,
        &message_endpoint,
        config.auth_header.as_deref(),
        1,
        "initialize",
        json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": { "name": "rushdino", "version": "0.1" }
        }),
    )
    .await?;

    // 4. Wait for initialize response (id=1)
    sse.wait_for_id(1).await?;

    // 5. Send tools/list
    post_jsonrpc(
        client,
        &message_endpoint,
        config.auth_header.as_deref(),
        2,
        "tools/list",
        json!({}),
    )
    .await?;

    // 6. Wait for tools/list response (id=2)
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

    Ok((tools, sse))
}

/// Execute a single MCP tool call on a fresh SSE connection.
pub(super) async fn call_mcp_tool(
    client: &reqwest::Client,
    sse_url: &str,
    auth_header: Option<&str>,
    tool_name: &str,
    arguments: Value,
) -> anyhow::Result<String> {
    // Open a new SSE stream for this call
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

    // Wait for endpoint
    let message_path = loop {
        match sse.next_event().await? {
            None => return Err(anyhow::anyhow!("SSE stream ended before endpoint event")),
            Some((evt, data)) if evt == "endpoint" => break data,
            Some(_) => {}
        }
    };

    let message_endpoint = resolve_message_endpoint(sse_url, &message_path);

    // initialize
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
