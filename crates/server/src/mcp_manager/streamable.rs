//! Streamable HTTP for both eras of MCP: the stateless 2026-07-28 protocol (`_meta` on every
//! request, mirrored `Mcp-*` headers, `server/discover`, `subscriptions/listen`) and the
//! `initialize` + `Mcp-Session-Id` sessions of 2025-03-26 through 2025-11-25.

use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use reqwest::{header, RequestBuilder, Response, StatusCode};
use serde_json::{json, Value};
use tracing::debug;

use super::{
    auth::{AuthError, McpAuth, SignInRequired},
    client::{CLIENT_NAME, MAX_LIST_PAGES, MCP_POST_TIMEOUT},
    elicitation::Retry,
    sse::SseReader,
    tool_headers::{encode_value, param_headers, HeaderParam},
};

/// The stateless revision ("MCP 2.0").
pub(super) const MODERN_VERSION: &str = "2026-07-28";
/// What RushDino asks for in a legacy `initialize`; the server answers with the one it speaks.
const LEGACY_VERSION: &str = "2025-11-25";
/// Legacy revisions RushDino can speak over Streamable HTTP, newest first.
const LEGACY_VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];

/// JSON-RPC codes only a 2026-07-28 server sends. Any of them proves the server is modern, so
/// the client corrects its request instead of falling back to `initialize`.
const HEADER_MISMATCH: i64 = -32020;
const MISSING_CLIENT_CAPABILITY: i64 = -32021;
const UNSUPPORTED_PROTOCOL_VERSION: i64 = -32022;
const METHOD_NOT_FOUND: i64 = -32601;

/// How a request to the MCP endpoint failed.
#[derive(Debug)]
pub(super) enum RpcError {
    /// The server answered with a JSON-RPC error, on a success or error HTTP status.
    Rpc {
        status: StatusCode,
        code: i64,
        message: String,
        data: Option<Value>,
    },
    /// An error HTTP status whose body is not a JSON-RPC error.
    Http { status: StatusCode, body: String },
    /// A legacy server no longer knows the session (404 on a request that carried it).
    SessionExpired,
    /// The operator has to sign in (again) before the server can be reached.
    SignInRequired(SignInRequired),
    /// The request never got an answer: transport failure, timeout or a malformed reply.
    Other(anyhow::Error),
}

impl RpcError {
    fn other(err: impl Into<anyhow::Error>) -> Self {
        Self::Other(err.into())
    }

    fn from_auth(err: AuthError) -> Self {
        match err {
            AuthError::SignInRequired(reason) => Self::SignInRequired(reason),
            AuthError::Other(err) => Self::Other(err),
        }
    }

    /// A JSON-RPC error only a 2026-07-28 server sends.
    pub(super) fn is_modern(&self) -> bool {
        matches!(
            self,
            Self::Rpc { code, .. }
                if [HEADER_MISMATCH, MISSING_CLIENT_CAPABILITY, UNSUPPORTED_PROTOCOL_VERSION]
                    .contains(code)
        )
    }

    /// The answer of a server that does not speak 2026-07-28 to a modern request: 400, 404 or
    /// 405 without a modern error body, or any non-modern JSON-RPC error to `server/discover`,
    /// which every modern server implements.
    pub(super) fn means_legacy_server(&self) -> bool {
        match self {
            _ if self.is_modern() => false,
            Self::Rpc { status, code, .. } => {
                status.is_success() || *code == METHOD_NOT_FOUND || is_fallback_status(*status)
            }
            Self::Http { status, .. } => is_fallback_status(*status),
            Self::SessionExpired | Self::SignInRequired(_) | Self::Other(_) => false,
        }
    }

    /// 400, 404 or 405: what an HTTP+SSE server answers to a POST on its stream URL.
    pub(super) fn means_no_streamable_endpoint(&self) -> bool {
        match self {
            _ if self.is_modern() => false,
            Self::Rpc { status, .. } | Self::Http { status, .. } => is_fallback_status(*status),
            Self::SessionExpired | Self::SignInRequired(_) | Self::Other(_) => false,
        }
    }

    /// The versions an `UnsupportedProtocolVersionError` says the server supports.
    pub(super) fn supported_versions(&self) -> Option<Vec<String>> {
        let Self::Rpc {
            code: UNSUPPORTED_PROTOCOL_VERSION,
            data: Some(data),
            ..
        } = self
        else {
            return None;
        };
        Some(
            data.get("supported")?
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
        )
    }
}

fn is_fallback_status(status: StatusCode) -> bool {
    matches!(status.as_u16(), 400 | 404 | 405)
}

/// The newest legacy revision both sides speak, from a server's list of supported versions.
pub(super) fn best_legacy_version(supported: &[String]) -> Option<&'static str> {
    LEGACY_VERSIONS
        .into_iter()
        .find(|version| supported.iter().any(|s| s == version))
}

enum Era {
    Modern,
    Legacy {
        /// Negotiated by `initialize`; sent as `MCP-Protocol-Version` on every later request.
        version: Mutex<Option<String>>,
        session: Mutex<Option<String>>,
    },
}

/// A Streamable HTTP connection to one MCP endpoint.
pub(super) struct StreamableClient {
    http: reqwest::Client,
    url: String,
    auth: McpAuth,
    era: Era,
    next_id: AtomicU64,
}

impl StreamableClient {
    fn new(http: reqwest::Client, url: &str, auth: &McpAuth, era: Era) -> Self {
        Self {
            http,
            url: url.to_owned(),
            auth: auth.clone(),
            era,
            next_id: AtomicU64::new(1),
        }
    }

    /// Asks a server for its versions and capabilities with a 2026-07-28 `server/discover`.
    /// An error that [`RpcError::means_legacy_server`] says the server is legacy.
    pub(super) async fn discover(
        http: &reqwest::Client,
        url: &str,
        auth: &McpAuth,
    ) -> Result<(Arc<Self>, Value), RpcError> {
        let client = Arc::new(Self::new(http.clone(), url, auth, Era::Modern));
        let result = client
            .request("server/discover", None, json!({}), &[], MCP_POST_TIMEOUT)
            .await?;
        Ok((client, result))
    }

    /// Opens a legacy session: `initialize` asking for `version`, then
    /// `notifications/initialized`. Returns the server's `initialize` result.
    pub(super) async fn initialize(
        http: &reqwest::Client,
        url: &str,
        auth: &McpAuth,
        version: Option<&str>,
    ) -> Result<(Arc<Self>, Value), RpcError> {
        let client = Arc::new(Self::new(
            http.clone(),
            url,
            auth,
            Era::Legacy {
                version: Mutex::new(None),
                session: Mutex::new(None),
            },
        ));
        let id = client.next_id();
        let body = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "initialize",
            "params": {
                "protocolVersion": version.unwrap_or(LEGACY_VERSION),
                "capabilities": {},
                "clientInfo": { "name": CLIENT_NAME, "version": env!("CARGO_PKG_VERSION") },
            },
        });
        let result = tokio::time::timeout(MCP_POST_TIMEOUT, async {
            let response = client
                .send(|auth| client.post(auth, "initialize", None, &[]).json(&body))
                .await?;
            let session = response
                .headers()
                .get("mcp-session-id")
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned);
            let result = client.read_response(response, id).await?;
            Ok::<_, RpcError>((session, result))
        })
        .await
        .map_err(|_| timed_out("initialize", MCP_POST_TIMEOUT))?;
        let (session, result) = result?;
        let negotiated = result
            .get("protocolVersion")
            .and_then(Value::as_str)
            .unwrap_or("2025-03-26")
            .to_owned();
        if let Era::Legacy {
            version,
            session: slot,
        } = &client.era
        {
            *lock(version) = Some(negotiated);
            *lock(slot) = session;
        }
        client.notify("notifications/initialized").await?;
        Ok((client, result))
    }

    pub(super) fn protocol_version(&self) -> String {
        match &self.era {
            Era::Modern => MODERN_VERSION.to_owned(),
            Era::Legacy { version, .. } => lock(version)
                .clone()
                .unwrap_or_else(|| LEGACY_VERSION.to_owned()),
        }
    }

    pub(super) fn is_modern(&self) -> bool {
        matches!(self.era, Era::Modern)
    }

    /// Every page of `tools/list`, and the server's freshness hint (`ttlMs`, 2026-07-28).
    pub(super) async fn list_tools(&self) -> Result<(Vec<Value>, Option<u64>), RpcError> {
        let mut tools = Vec::new();
        let mut ttl_ms = None;
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_LIST_PAGES {
            let params = cursor.map_or_else(|| json!({}), |cursor| json!({ "cursor": cursor }));
            let result = self
                .request("tools/list", None, params, &[], MCP_POST_TIMEOUT)
                .await?;
            let page = result
                .get("tools")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    RpcError::other(anyhow::anyhow!(
                        "Unexpected tools/list response shape: {result}"
                    ))
                })?;
            tools.extend(page.iter().cloned());
            ttl_ms = ttl_ms.or_else(|| result.get("ttlMs").and_then(Value::as_u64));
            cursor = result
                .get("nextCursor")
                .and_then(Value::as_str)
                .map(str::to_owned);
            if cursor.is_none() {
                break;
            }
        }
        Ok((tools, ttl_ms))
    }

    /// `tools/call`, returning the JSON-RPC `result`. A retry carries the answers to what the
    /// server asked and echoes its state; the name and arguments stay the same.
    pub(super) async fn call_tool(
        &self,
        name: &str,
        headers: &[HeaderParam],
        arguments: Value,
        retry: Option<&Retry>,
        timeout: Duration,
    ) -> Result<Value, RpcError> {
        let extra = if self.is_modern() {
            param_headers(headers, &arguments)
        } else {
            Vec::new()
        };
        let mut params = json!({ "name": name, "arguments": arguments });
        if let Some(retry) = retry {
            retry.add_to(&mut params);
        }
        self.request("tools/call", Some(name), params, &extra, timeout)
            .await
    }

    /// Opens the stream that carries `notifications/tools/list_changed`: `subscriptions/listen`
    /// on a modern server, the GET stream of a legacy session. `None` when the server offers
    /// no such stream.
    pub(super) async fn open_change_stream(&self) -> Result<Option<ChangeStream>, RpcError> {
        match &self.era {
            Era::Modern => self.listen_for_tool_changes().await,
            Era::Legacy { .. } => self.open_legacy_stream().await,
        }
    }

    async fn listen_for_tool_changes(&self) -> Result<Option<ChangeStream>, RpcError> {
        let id = self.next_id();
        let body = self.envelope(
            id,
            "subscriptions/listen",
            json!({ "notifications": { "toolsListChanged": true } }),
        );
        let response = tokio::time::timeout(
            MCP_POST_TIMEOUT,
            self.send(|auth| {
                self.post(auth, "subscriptions/listen", None, &[])
                    .json(&body)
            }),
        )
        .await
        .map_err(|_| timed_out("subscriptions/listen", MCP_POST_TIMEOUT))??;
        if !response.status().is_success() {
            return Err(error_from_status(response).await);
        }
        if !is_event_stream(&response) {
            // A plain JSON answer ends the subscription at once: nothing to listen to.
            return Ok(None);
        }
        let mut sse = SseReader::new(response.bytes_stream());
        let acknowledged = tokio::time::timeout(MCP_POST_TIMEOUT, async {
            loop {
                let Some((_, data)) = sse.next_event().await? else {
                    return Ok::<_, anyhow::Error>(None);
                };
                let Ok(message) = serde_json::from_str::<Value>(&data) else {
                    continue;
                };
                if message["method"] == "notifications/subscriptions/acknowledged" {
                    return Ok(Some(message));
                }
                if message.get("id").and_then(Value::as_u64) == Some(id) {
                    return Ok(None);
                }
            }
        })
        .await
        .map_err(|_| timed_out("subscriptions/listen", MCP_POST_TIMEOUT))?
        .map_err(RpcError::Other)?;
        let agreed = acknowledged.is_some_and(|ack| {
            ack.pointer("/params/notifications/toolsListChanged") == Some(&Value::Bool(true))
        });
        Ok(agreed.then_some(ChangeStream {
            sse,
            listen_id: Some(id),
        }))
    }

    async fn open_legacy_stream(&self) -> Result<Option<ChangeStream>, RpcError> {
        let request = |auth: Option<&str>| {
            self.with_session(authorized(self.http.get(&self.url), auth))
                .header(header::ACCEPT, "text/event-stream")
        };
        let response = tokio::time::timeout(MCP_POST_TIMEOUT, self.send(request))
            .await
            .map_err(|_| timed_out("GET stream", MCP_POST_TIMEOUT))??;
        let status = response.status();
        if status == StatusCode::METHOD_NOT_ALLOWED {
            return Ok(None);
        }
        if status == StatusCode::NOT_FOUND && self.session_id().is_some() {
            return Err(RpcError::SessionExpired);
        }
        if !status.is_success() {
            return Err(error_from_status(response).await);
        }
        Ok(Some(ChangeStream {
            sse: SseReader::new(response.bytes_stream()),
            listen_id: None,
        }))
    }

    /// Waits on a change stream: `Ok` when the server reports a new tool set, an error when
    /// the stream ends. Answers the `ping` a legacy server may send on it.
    pub(super) async fn wait_for_tool_change(
        &self,
        stream: &mut ChangeStream,
    ) -> anyhow::Result<()> {
        loop {
            let Some((_, data)) = stream.sse.next_event().await? else {
                return Err(anyhow::anyhow!("MCP change stream closed"));
            };
            let Ok(message) = serde_json::from_str::<Value>(&data) else {
                continue;
            };
            if message["method"] == "notifications/tools/list_changed" {
                return Ok(());
            }
            if message.get("method").is_some() && message.get("id").is_some() {
                self.answer_server_request(&message).await;
                continue;
            }
            if stream.listen_id.is_some()
                && message.get("id").and_then(Value::as_u64) == stream.listen_id
            {
                return Err(anyhow::anyhow!("the MCP server ended the subscription"));
            }
        }
    }

    async fn request(
        &self,
        method: &str,
        name: Option<&str>,
        params: Value,
        extra_headers: &[(String, String)],
        timeout: Duration,
    ) -> Result<Value, RpcError> {
        let id = self.next_id();
        let body = self.envelope(id, method, params);
        tokio::time::timeout(timeout, async {
            let response = self
                .send(|auth| self.post(auth, method, name, extra_headers).json(&body))
                .await?;
            self.read_response(response, id).await
        })
        .await
        .map_err(|_| timed_out(method, timeout))?
    }

    async fn notify(&self, method: &str) -> Result<(), RpcError> {
        let body = json!({ "jsonrpc": "2.0", "method": method });
        let response = tokio::time::timeout(
            MCP_POST_TIMEOUT,
            self.send(|auth| self.post(auth, method, None, &[]).json(&body)),
        )
        .await
        .map_err(|_| timed_out(method, MCP_POST_TIMEOUT))??;
        if response.status().is_success() {
            Ok(())
        } else {
            Err(error_from_status(response).await)
        }
    }

    /// Reads the answer to request `id`: one JSON object, or an SSE stream that may carry
    /// notifications (and, from a legacy server, requests) before the response.
    async fn read_response(&self, response: Response, id: u64) -> Result<Value, RpcError> {
        let status = response.status();
        if status == StatusCode::NOT_FOUND && self.session_id().is_some() {
            return Err(RpcError::SessionExpired);
        }
        if !status.is_success() {
            return Err(error_from_status(response).await);
        }
        if !is_event_stream(&response) {
            let message: Value = response.json().await.map_err(RpcError::other)?;
            return result_of(status, message);
        }
        let mut sse = SseReader::new(response.bytes_stream());
        loop {
            let Some((_, data)) = sse.next_event().await.map_err(RpcError::Other)? else {
                return Err(RpcError::other(anyhow::anyhow!(
                    "the MCP server closed the response stream before answering"
                )));
            };
            let Ok(message) = serde_json::from_str::<Value>(&data) else {
                continue;
            };
            let is_request = message.get("method").is_some();
            if !is_request && message.get("id").and_then(Value::as_u64) == Some(id) {
                return result_of(status, message);
            }
            if is_request && message.get("id").is_some() {
                self.answer_server_request(&message).await;
            }
        }
    }

    /// A legacy server may ask the client something on a stream. RushDino declares no client
    /// capabilities, so it answers `ping` and refuses the rest. A modern server never asks.
    async fn answer_server_request(&self, message: &Value) {
        if self.is_modern() {
            return;
        }
        let id = message["id"].clone();
        let reply = if message["method"] == "ping" {
            json!({ "jsonrpc": "2.0", "id": id, "result": {} })
        } else {
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": METHOD_NOT_FOUND, "message": "RushDino does not handle this request" },
            })
        };
        let sent = tokio::time::timeout(
            MCP_POST_TIMEOUT,
            self.send(|auth| self.post(auth, "", None, &[]).json(&reply)),
        )
        .await;
        if !matches!(sent, Ok(Ok(ref response)) if response.status().is_success()) {
            debug!(url = %self.url, "mcp: could not answer a server request");
        }
    }

    fn next_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    /// The JSON-RPC request, with the per-request `_meta` a modern server requires.
    fn envelope(&self, id: u64, method: &str, mut params: Value) -> Value {
        if self.is_modern() {
            let meta = json!({
                "io.modelcontextprotocol/protocolVersion": MODERN_VERSION,
                "io.modelcontextprotocol/clientInfo": {
                    "name": CLIENT_NAME,
                    "version": env!("CARGO_PKG_VERSION"),
                },
                // Form questions reach the operator as cards (see `elicitation`).
                "io.modelcontextprotocol/clientCapabilities": { "elicitation": { "form": {} } },
            });
            if let Some(object) = params.as_object_mut() {
                object.insert("_meta".to_owned(), meta);
            }
        }
        json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
    }

    /// Sends the request `build` makes with an `Authorization` header. When the server turns
    /// an OAuth token down, renews it and tries once more.
    async fn send(
        &self,
        build: impl Fn(Option<&str>) -> RequestBuilder,
    ) -> Result<Response, RpcError> {
        let header = self.auth.header().await.map_err(RpcError::from_auth)?;
        let response = build(header.as_deref())
            .send()
            .await
            .map_err(RpcError::other)?;
        if response.status() != StatusCode::UNAUTHORIZED {
            return Ok(response);
        }
        let Some(renewed) = self
            .auth
            .after_rejection(header.as_deref())
            .await
            .map_err(RpcError::from_auth)?
        else {
            return Ok(response);
        };
        let response = build(Some(&renewed))
            .send()
            .await
            .map_err(RpcError::other)?;
        if response.status() == StatusCode::UNAUTHORIZED {
            return Err(RpcError::SignInRequired(SignInRequired(format!(
                "{} turned down the sign-in: sign in again",
                self.url
            ))));
        }
        Ok(response)
    }

    fn post(
        &self,
        auth: Option<&str>,
        method: &str,
        name: Option<&str>,
        extra: &[(String, String)],
    ) -> RequestBuilder {
        let mut request = authorized(self.http.post(&self.url), auth)
            .header(header::ACCEPT, "application/json, text/event-stream");
        if self.is_modern() {
            request = request
                .header("MCP-Protocol-Version", MODERN_VERSION)
                .header("Mcp-Method", method);
            if let Some(name) = name {
                request = request.header("Mcp-Name", encode_value(name));
            }
            for (key, value) in extra {
                request = request.header(key.as_str(), value.as_str());
            }
            request
        } else {
            self.with_session(request)
        }
    }

    fn with_session(&self, mut request: RequestBuilder) -> RequestBuilder {
        if let Era::Legacy { version, session } = &self.era {
            if let Some(version) = lock(version).as_deref() {
                request = request.header("MCP-Protocol-Version", version);
            }
            if let Some(session) = lock(session).as_deref() {
                request = request.header("Mcp-Session-Id", session);
            }
        }
        request
    }

    fn session_id(&self) -> Option<String> {
        match &self.era {
            Era::Legacy { session, .. } => lock(session).clone(),
            Era::Modern => None,
        }
    }
}

/// An open stream of server-to-client change notifications.
pub(super) struct ChangeStream {
    sse: SseReader,
    /// The `subscriptions/listen` request ID; its response means the server ended it.
    listen_id: Option<u64>,
}

fn authorized(request: RequestBuilder, auth: Option<&str>) -> RequestBuilder {
    match auth {
        Some(auth) => request.header(header::AUTHORIZATION, auth),
        None => request,
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn is_event_stream(response: &Response) -> bool {
    response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/event-stream"))
}

fn timed_out(method: &str, timeout: Duration) -> RpcError {
    RpcError::other(anyhow::anyhow!(
        "MCP request '{method}' timed out after {}s",
        timeout.as_secs()
    ))
}

/// The `result` of a JSON-RPC response, or its `error`.
fn result_of(status: StatusCode, message: Value) -> Result<Value, RpcError> {
    if let Some(error) = message.get("error") {
        return Err(rpc_error(status, error));
    }
    match message.get("result") {
        Some(result) => Ok(result.clone()),
        None => Err(RpcError::other(anyhow::anyhow!(
            "Unexpected MCP response: {message}"
        ))),
    }
}

fn rpc_error(status: StatusCode, error: &Value) -> RpcError {
    RpcError::Rpc {
        status,
        code: error.get("code").and_then(Value::as_i64).unwrap_or(0),
        message: error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        data: error.get("data").cloned(),
    }
}

/// An error HTTP status: the JSON-RPC error in its body, if there is one.
async fn error_from_status(response: Response) -> RpcError {
    let status = response.status();
    let body: String = tokio::time::timeout(Duration::from_secs(10), response.text())
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default();
    if let Some(error) = serde_json::from_str::<Value>(&body)
        .ok()
        .and_then(|message| message.get("error").cloned())
    {
        return rpc_error(status, &error);
    }
    RpcError::Http {
        status,
        body: body.chars().take(300).collect(),
    }
}
