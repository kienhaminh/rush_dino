//! Streamable HTTP negotiation starts with stateless `server/discover`, then tries
//! `initialize` for servers that use sessions.

use std::{sync::Arc, time::Duration};

use serde_json::{json, Value};
use tracing::{debug, warn};

use rushdino_common::{AppError, McpServerConfig, ProviderFailure};

use super::{
    auth::McpAuth,
    elicitation::{InputRequired, Retry},
    streamable::{best_legacy_version, ChangeStream, RpcError, StreamableClient, MODERN_VERSION},
    tool_headers::{header_params, HeaderParam},
};

pub(super) const CLIENT_NAME: &str = "rushdino";
const MCP_CALL_TIMEOUT: Duration = Duration::from_secs(60);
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

/// The protocol family a server answered with, remembered so a reconnect starts there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Era {
    /// Stateless Streamable HTTP, 2026-07-28.
    Modern,
    /// Streamable HTTP with `initialize` and sessions, 2025-03-26 to 2025-11-25.
    LegacyHttp,
}

pub(super) enum SessionCallError {
    SessionClosed,
    Other(anyhow::Error),
}

/// A live connection that can call tools.
#[derive(Clone)]
pub(super) struct McpClient(Arc<StreamableClient>);

impl McpClient {
    pub(super) fn protocol_version(&self) -> String {
        self.0.protocol_version()
    }

    pub(super) fn same_as(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// `tools/call`; `retry` answers what the server asked on the previous try.
    pub(super) async fn call_tool(
        &self,
        tool_name: &str,
        headers: &[HeaderParam],
        arguments: Value,
        retry: Option<&Retry>,
    ) -> Result<CallOutcome, SessionCallError> {
        match self
            .0
            .call_tool(tool_name, headers, arguments, retry, MCP_CALL_TIMEOUT)
            .await
        {
            Ok(result) => call_outcome(&result).map_err(SessionCallError::Other),
            Err(RpcError::SessionExpired) => Err(SessionCallError::SessionClosed),
            Err(err) => Err(SessionCallError::Other(into_anyhow(err))),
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
            Self::Stream { stream, client } => client.wait_for_tool_change(stream).await,
            Self::Relist(after) => {
                tokio::time::sleep(*after).await;
                Ok(())
            }
        }
    }
}

struct Opened {
    client: Arc<StreamableClient>,
    era: Era,
    /// The `server/discover` or `initialize` result.
    handshake: Value,
}

/// Negotiates the protocol, starting from the last successful handshake when known.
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
                    return Ok(Opened {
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
    let (client, handshake) = StreamableClient::initialize(http, url, auth, legacy_version)
        .await
        .map_err(into_anyhow)?;
    Ok(Opened {
        client,
        era: Era::LegacyHttp,
        handshake,
    })
}

/// Connects to a server, lists its tools and opens its change notifications.
pub(super) async fn connect(
    http: &reqwest::Client,
    config: &McpServerConfig,
    auth: &McpAuth,
    hint: Option<Era>,
) -> anyhow::Result<Connected> {
    let Opened {
        client,
        era,
        handshake,
    } = open(http, config, auth, hint).await?;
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
        client: McpClient(client),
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
    let Opened { client, .. } = open(http, config, auth, hint).await?;
    let result = client
        .call_tool(tool_name, headers, arguments, retry, MCP_CALL_TIMEOUT)
        .await
        .map_err(into_anyhow)?;
    call_outcome(&result)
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
fn call_outcome(result: &Value) -> anyhow::Result<CallOutcome> {
    match InputRequired::from_result(result) {
        Some(needed) => needed.map(CallOutcome::NeedsInput),
        None => tool_call_text(result).map(CallOutcome::Done),
    }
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
fn parse_tools(server: &str, tools: &[Value], check_headers: bool) -> Vec<McpDiscoveredTool> {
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
fn tool_call_text(result: &Value) -> anyhow::Result<String> {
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
fn into_anyhow(err: RpcError) -> anyhow::Error {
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

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;
