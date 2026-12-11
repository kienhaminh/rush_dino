//! One MCP server, whatever revision it speaks. [`connect`] finds the transport the way the
//! 2026-07-28 spec asks a dual-era client to: a stateless `server/discover` first, then a
//! legacy Streamable HTTP `initialize`, then the deprecated HTTP+SSE stream.

use std::{sync::Arc, time::Duration};

use serde_json::{json, Value};
use tracing::{debug, warn};

use rushdino_common::{AppError, McpServerConfig, ProviderFailure};

use super::{
    auth::{AuthError, McpAuth},
    elicitation::{InputRequired, Retry},
    legacy_sse::{self, McpSession, SessionCallError},
    sse::SseReader,
    streamable::{best_legacy_version, ChangeStream, RpcError, StreamableClient, MODERN_VERSION},
    tool_headers::{header_params, HeaderParam},
};

pub(super) const CLIENT_NAME: &str = "rushdino";
pub(super) const MCP_CALL_TIMEOUT: Duration = Duration::from_secs(60);
pub(super) const MCP_POST_TIMEOUT: Duration = Duration::from_secs(30);
/// Upper bound on `tools/list` pages, so a server that keeps returning a cursor cannot loop.
pub(super) const MAX_LIST_PAGES: usize = 50;

/// How long a server without change notifications keeps its tool set before it is listed
/// again: half an hour, or the server's `ttlMs` when that is longer, up to six hours. A short
/// `ttlMs` only forbids caching (Gmail sends 0); polling that often would spend its quota.
const MIN_RELIST: Duration = Duration::from_secs(30 * 60);
const MAX_RELIST: Duration = Duration::from_secs(6 * 60 * 60);

/// A single tool discovered from a remote MCP server.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct McpDiscoveredTool {
    pub(super) name: String,
    pub(super) description: String,
    /// Explicit, non-conflicting read-only effect hint.
    pub(super) read_only: bool,
    /// JSON Schema for the tool parameters.
    pub(super) parameters: Value,
    /// Arguments mirrored into `Mcp-Param-*` headers (2026-07-28 `x-mcp-header`).
    pub(super) headers: Vec<HeaderParam>,
}

/// The transport a server answered on, remembered so a reconnect starts there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Era {
    /// Stateless Streamable HTTP, 2026-07-28.
    Modern,
    /// Streamable HTTP with `initialize` and sessions, 2025-03-26 to 2025-11-25.
    LegacyHttp,
    /// The deprecated HTTP+SSE transport, 2024-11-05.
    LegacySse,
}

/// A live connection that can call tools.
#[derive(Clone)]
pub(super) enum McpClient {
    Streamable(Arc<StreamableClient>),
    LegacySse(Arc<McpSession>),
}

impl McpClient {
    pub(super) fn protocol_version(&self) -> String {
        match self {
            Self::Streamable(client) => client.protocol_version(),
            Self::LegacySse(_) => "2024-11-05".to_owned(),
        }
    }

    pub(super) fn same_as(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Streamable(a), Self::Streamable(b)) => Arc::ptr_eq(a, b),
            (Self::LegacySse(a), Self::LegacySse(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    /// Fails the calls still waiting on a connection that is going away.
    pub(super) fn close(&self) {
        if let Self::LegacySse(session) = self {
            session.fail_all_pending("MCP session closed");
        }
    }

    /// `tools/call`; `retry` answers what the server asked on the previous try.
    pub(super) async fn call_tool(
        &self,
        tool_name: &str,
        headers: &[HeaderParam],
        arguments: Value,
        retry: Option<&Retry>,
    ) -> Result<CallOutcome, SessionCallError> {
        match self {
            Self::LegacySse(session) => session
                .call_tool(tool_name, arguments)
                .await
                .map(CallOutcome::Done),
            Self::Streamable(client) => {
                match client
                    .call_tool(tool_name, headers, arguments, retry, MCP_CALL_TIMEOUT)
                    .await
                {
                    Ok(result) => call_outcome(&result).map_err(SessionCallError::Other),
                    Err(RpcError::SessionExpired) => Err(SessionCallError::SessionClosed),
                    Err(err) => Err(SessionCallError::Other(into_anyhow(err))),
                }
            }
        }
    }
}

/// A connected server: its client, its tools and how to learn that the tools changed.
pub(super) struct Connected {
    pub(super) client: McpClient,
    pub(super) era: Era,
    pub(super) tools: Vec<McpDiscoveredTool>,
    pub(super) watch: ChangeWatch,
}

/// How the watcher learns that a server's tool set changed.
pub(super) enum ChangeWatch {
    /// The HTTP+SSE stream, which also carries every response of the session.
    LegacySse {
        sse: SseReader,
        session: Arc<McpSession>,
    },
    /// `subscriptions/listen` (2026-07-28) or a legacy session's GET stream.
    Stream {
        stream: ChangeStream,
        client: Arc<StreamableClient>,
    },
    /// No notification stream: list again after this long.
    Relist(Duration),
}

impl ChangeWatch {
    /// Returns `Ok` when the tool set should be listed again, an error when the connection
    /// is lost.
    pub(super) async fn changed(&mut self) -> anyhow::Result<()> {
        match self {
            Self::LegacySse { sse, session } => drive_legacy_sse(session, sse).await,
            Self::Stream { stream, client } => client.wait_for_tool_change(stream).await,
            Self::Relist(after) => {
                tokio::time::sleep(*after).await;
                Ok(())
            }
        }
    }
}

/// Dispatches responses on an HTTP+SSE session and returns when the server reports a
/// tool-set change; errors when the stream ends.
async fn drive_legacy_sse(session: &McpSession, sse: &mut SseReader) -> anyhow::Result<()> {
    loop {
        let Some((_, data)) = sse.next_event().await? else {
            return Err(anyhow::anyhow!("MCP session closed"));
        };
        let Ok(message) = serde_json::from_str::<Value>(&data) else {
            continue;
        };
        if let Some(id) = message.get("id").and_then(Value::as_u64) {
            session.resolve_pending(id, message);
            continue;
        }
        if message["method"] == "notifications/tools/list_changed" {
            return Ok(());
        }
    }
}

/// What era detection found.
enum Opened {
    Streamable {
        client: Arc<StreamableClient>,
        era: Era,
        /// The `server/discover` or `initialize` result.
        handshake: Value,
    },
    LegacySse,
}

/// Finds the server's transport, starting from `hint` when a past connection found it.
async fn open(
    http: &reqwest::Client,
    config: &McpServerConfig,
    auth: &McpAuth,
    hint: Option<Era>,
) -> anyhow::Result<Opened> {
    let url = config.url.as_str();
    let mut legacy_version = None;
    if matches!(hint, None | Some(Era::Modern)) {
        match StreamableClient::discover(http, url, auth).await {
            Ok((client, handshake)) => {
                let versions = string_list(&handshake, "supportedVersions");
                if versions.is_empty() || versions.iter().any(|v| v == MODERN_VERSION) {
                    return Ok(Opened::Streamable {
                        client,
                        era: Era::Modern,
                        handshake,
                    });
                }
                legacy_version = best_legacy_version(&versions);
                if legacy_version.is_none() {
                    return Err(no_common_version(&config.name, &versions));
                }
            }
            Err(err) if err.is_modern() => {
                let Some(versions) = err.supported_versions() else {
                    return Err(into_anyhow(err));
                };
                legacy_version = best_legacy_version(&versions);
                if legacy_version.is_none() {
                    return Err(no_common_version(&config.name, &versions));
                }
            }
            Err(err) if err.means_legacy_server() => {
                debug!(server = %config.name, error = ?err, "mcp: not a 2026-07-28 server");
            }
            Err(err) => return Err(into_anyhow(err)),
        }
    }
    if hint != Some(Era::LegacySse) {
        match StreamableClient::initialize(http, url, auth, legacy_version).await {
            Ok((client, handshake)) => {
                return Ok(Opened::Streamable {
                    client,
                    era: Era::LegacyHttp,
                    handshake,
                });
            }
            Err(err) if legacy_version.is_none() && err.means_no_streamable_endpoint() => {
                debug!(server = %config.name, error = ?err, "mcp: no Streamable HTTP endpoint");
            }
            Err(err) => return Err(into_anyhow(err)),
        }
    }
    Ok(Opened::LegacySse)
}

/// Connects to a server, lists its tools and opens its change notifications.
pub(super) async fn connect(
    http: &reqwest::Client,
    config: &McpServerConfig,
    auth: &McpAuth,
    hint: Option<Era>,
) -> anyhow::Result<Connected> {
    let (client, era, handshake) = match open(http, config, auth, hint).await? {
        Opened::LegacySse => {
            let header = legacy_header(auth).await?;
            let (tools, sse, session) = legacy_sse::discover_tools(http, config, header).await?;
            return Ok(Connected {
                client: McpClient::LegacySse(Arc::clone(&session)),
                era: Era::LegacySse,
                tools,
                watch: ChangeWatch::LegacySse { sse, session },
            });
        }
        Opened::Streamable {
            client,
            era,
            handshake,
        } => (client, era, handshake),
    };
    let (listed, ttl_ms) = client.list_tools().await.map_err(into_anyhow)?;
    let tools = parse_tools(&config.name, &listed, client.is_modern());
    let announces_changes =
        handshake.pointer("/capabilities/tools/listChanged") == Some(&Value::Bool(true));
    let stream = if announces_changes {
        client.open_change_stream().await.unwrap_or_else(|err| {
            warn!(server = %config.name, error = ?err, "mcp: no change notifications; listing tools on a timer");
            None
        })
    } else {
        None
    };
    let watch = match stream {
        Some(stream) => ChangeWatch::Stream {
            stream,
            client: Arc::clone(&client),
        },
        None => ChangeWatch::Relist(relist_after(ttl_ms)),
    };
    Ok(Connected {
        client: McpClient::Streamable(client),
        era,
        tools,
        watch,
    })
}

/// One tool call on a fresh connection, for when the watcher holds none.
#[allow(clippy::too_many_arguments)]
pub(super) async fn call_once(
    http: &reqwest::Client,
    config: &McpServerConfig,
    auth: &McpAuth,
    hint: Option<Era>,
    tool_name: &str,
    headers: &[HeaderParam],
    arguments: Value,
    retry: Option<&Retry>,
) -> anyhow::Result<CallOutcome> {
    match open(http, config, auth, hint).await? {
        Opened::Streamable { client, .. } => {
            let result = client
                .call_tool(tool_name, headers, arguments, retry, MCP_CALL_TIMEOUT)
                .await
                .map_err(into_anyhow)?;
            call_outcome(&result)
        }
        Opened::LegacySse => {
            let header = legacy_header(auth).await?;
            legacy_sse::call_mcp_tool(http, &config.url, header.as_deref(), tool_name, arguments)
                .await
                .map(CallOutcome::Done)
        }
    }
}

/// What a `tools/call` came back with.
#[derive(Debug)]
pub(super) enum CallOutcome {
    /// The text the model gets.
    Done(String),
    /// The server asks for input (such as the operator's approval) and wants the call again.
    NeedsInput(InputRequired),
}

/// A `tools/call` result as an outcome; `isError` is an error.
pub(super) fn call_outcome(result: &Value) -> anyhow::Result<CallOutcome> {
    match InputRequired::from_result(result) {
        Some(needed) => needed.map(CallOutcome::NeedsInput),
        None => tool_call_text(result).map(CallOutcome::Done),
    }
}

/// The header of an HTTP+SSE session, fixed for its life: an expired token fails the session
/// and the reconnect brings a fresh one.
async fn legacy_header(auth: &McpAuth) -> anyhow::Result<Option<String>> {
    auth.header().await.map_err(|err| match err {
        AuthError::SignInRequired(reason) => anyhow::Error::new(reason),
        AuthError::Other(err) => err,
    })
}

fn relist_after(ttl_ms: Option<u64>) -> Duration {
    ttl_ms.map_or(MIN_RELIST, |ms| {
        Duration::from_millis(ms).clamp(MIN_RELIST, MAX_RELIST)
    })
}

fn string_list(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn no_common_version(server: &str, supported: &[String]) -> anyhow::Error {
    anyhow::anyhow!(
        "MCP server '{server}' supports protocol versions {supported:?}, none of which RushDino speaks"
    )
}

/// The tools of a `tools/list` result. On 2026-07-28 Streamable HTTP a tool with an invalid
/// `x-mcp-header` annotation is left out, as the spec requires.
pub(super) fn parse_tools(
    server: &str,
    tools: &[Value],
    check_headers: bool,
) -> Vec<McpDiscoveredTool> {
    tools
        .iter()
        .filter_map(|tool| {
            let name = tool.get("name")?.as_str()?.to_owned();
            let description = tool
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let parameters = tool
                .get("inputSchema")
                .cloned()
                .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
            let headers = if check_headers {
                match header_params(&parameters) {
                    Ok(headers) => headers,
                    Err(reason) => {
                        warn!(server, tool = %name, %reason, "mcp: leaving out a tool with an invalid x-mcp-header");
                        return None;
                    }
                }
            } else {
                Vec::new()
            };
            Some(McpDiscoveredTool {
                name,
                description,
                read_only: tool.pointer("/annotations/readOnlyHint").and_then(Value::as_bool) == Some(true)
                    && tool.pointer("/annotations/destructiveHint").and_then(Value::as_bool) != Some(true),
                parameters,
                headers,
            })
        })
        .collect()
}

/// The text a `tools/call` result hands the model: its text content, or its structured
/// content when it has no text. `isError` and an unanswered request for input are errors.
pub(super) fn tool_call_text(result: &Value) -> anyhow::Result<String> {
    if result.get("resultType").and_then(Value::as_str) == Some("input_required") {
        return Err(anyhow::anyhow!(
            "the MCP server needs the operator's input (such as an approval) before it runs \
             this tool, and RushDino cannot ask for it yet"
        ));
    }
    let content = result
        .get("content")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("Unexpected tools/call response: {result}"))?;
    let mut text = content
        .iter()
        .filter(|item| item.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|item| item.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n");
    if text.is_empty() {
        if let Some(structured) = result.get("structuredContent").filter(|v| !v.is_null()) {
            text = structured.to_string();
        }
    }
    if result.get("isError") == Some(&Value::Bool(true)) {
        return Err(anyhow::anyhow!("the MCP server reported an error: {text}"));
    }
    Ok(text)
}

/// A failed request as a tool error: HTTP failures keep their kind (a 429 is rate limiting).
pub(super) fn into_anyhow(err: RpcError) -> anyhow::Error {
    match err {
        RpcError::Rpc {
            status,
            code,
            message,
            data,
        } => {
            let error = json!({ "code": code, "message": message, "data": data });
            if status.is_success() {
                anyhow::anyhow!("MCP JSON-RPC error: {error}")
            } else {
                anyhow::Error::new(AppError::ProviderFailed(ProviderFailure::http(
                    status,
                    &error.to_string(),
                )))
            }
        }
        RpcError::Http { status, body } => anyhow::Error::new(AppError::ProviderFailed(
            ProviderFailure::http(status, &body),
        )),
        RpcError::SessionExpired => anyhow::anyhow!("the MCP server ended the session"),
        RpcError::SignInRequired(reason) => anyhow::Error::new(reason),
        RpcError::Other(err) => err,
    }
}

/// A non-success MCP response as a typed failure, so tool errors carry its kind.
pub(super) async fn http_failure(resp: reqwest::Response) -> anyhow::Error {
    let status = resp.status();
    let body: String = tokio::time::timeout(Duration::from_secs(10), resp.text())
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default()
        .chars()
        .take(300)
        .collect();
    anyhow::Error::new(AppError::ProviderFailed(ProviderFailure::http(
        status, &body,
    )))
}

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;
