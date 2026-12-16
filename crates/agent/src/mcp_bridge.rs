//! Ephemeral per-turn loopback MCP tool bridge for headless CLI turns.
//! Binds exclusively to `127.0.0.1:0`, requires a 256-bit per-turn Bearer token,
//! and executes only the allowed RushDino tools through `tool_orchestrator`.

use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
};

use axum::{
    extract::State,
    http::{header::AUTHORIZATION, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use rushdino_common::{rich_content::RichContentBlock, RichContent};
use rushdino_providers::{
    types::{McpBridgeEndpoint, ToolDefinition},
    Provider,
};
use rushdino_security::{taint::TaintLevel, SecretRedactor};
use serde_json::{json, Value};
use tokio::{
    net::TcpListener,
    sync::{mpsc, oneshot},
    task::JoinHandle,
};
use uuid::Uuid;

use crate::{
    react_loop::StreamingEvent, runtime_context::ToolExecutionContext,
    tool_call_metrics::ToolCallObserver, tool_contract::ToolInvocation,
    tool_orchestrator::execute_invocation, tool_registry::ToolRegistry,
    tool_router::ToolTimingRecord, tracing::TraceContext,
};

#[derive(Default)]
struct BridgeStats {
    timing: Vec<ToolTimingRecord>,
    presented: Option<RichContent>,
    ui_widgets: Vec<RichContentBlock>,
}

#[derive(Clone)]
struct BridgeState {
    bearer_token: String,
    registry: Arc<ToolRegistry>,
    exec_ctx: ToolExecutionContext,
    base_taint: TaintLevel,
    event_tx: Option<mpsc::Sender<StreamingEvent>>,
    trace: Option<Arc<TraceContext>>,
    observer: Option<ToolCallObserver>,
    provider: Arc<Provider>,
    redactor: Option<Arc<SecretRedactor>>,
    allowed_tools: Vec<ToolDefinition>,
    stats: Arc<Mutex<BridgeStats>>,
    /// The latest `send_user` message, so closing text that adds no message is not streamed.
    sent_reply: crate::react_loop::SentReply,
}

pub(crate) struct McpToolBridge {
    endpoint: McpBridgeEndpoint,
    stats: Arc<Mutex<BridgeStats>>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    handle: Option<JoinHandle<()>>,
}

impl McpToolBridge {
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn start(
        registry: Arc<ToolRegistry>,
        exec_ctx: ToolExecutionContext,
        base_taint: TaintLevel,
        event_tx: Option<mpsc::Sender<StreamingEvent>>,
        trace: Option<Arc<TraceContext>>,
        observer: Option<ToolCallObserver>,
        provider: Arc<Provider>,
        allowed_tools: Vec<ToolDefinition>,
        sent_reply: crate::react_loop::SentReply,
    ) -> rushdino_common::Result<Self> {
        let token = generate_bearer_token();
        let redactor = trace
            .as_ref()
            .map(|t| t.store.secret_redactor())
            .or_else(|| observer.as_ref().map(|o| o.store.secret_redactor()));
        let stats = Arc::new(Mutex::new(BridgeStats::default()));
        let tool_names = allowed_tools.iter().map(|t| t.name.clone()).collect();

        let state = BridgeState {
            bearer_token: token.clone(),
            registry,
            exec_ctx,
            base_taint,
            event_tx,
            trace,
            observer,
            provider,
            redactor,
            allowed_tools,
            stats: stats.clone(),
            sent_reply,
        };

        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr: SocketAddr = listener.local_addr()?;
        let url = format!("http://{addr}/mcp");

        let app = Router::new()
            .route("/mcp", post(handle_mcp_rpc))
            .with_state(state);

        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        let handle = tokio::spawn(async move {
            let server = axum::serve(listener, app).with_graceful_shutdown(async {
                let _ = shutdown_rx.await;
            });
            if let Err(err) = server.await {
                tracing::debug!(%err, "ephemeral MCP bridge exited");
            }
        });

        Ok(Self {
            endpoint: McpBridgeEndpoint {
                url,
                bearer_token: token,
                server_name: "rushdino".to_owned(),
                tool_names,
            },
            stats,
            shutdown_tx: Some(shutdown_tx),
            handle: Some(handle),
        })
    }

    pub(crate) fn endpoint(&self) -> McpBridgeEndpoint {
        self.endpoint.clone()
    }

    pub(crate) async fn close(
        mut self,
    ) -> (
        Vec<ToolTimingRecord>,
        Option<RichContent>,
        Vec<RichContentBlock>,
    ) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(handle) = self.handle.take() {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), handle).await;
        }
        let mut guard = self.stats.lock().unwrap_or_else(|e| e.into_inner());
        (
            std::mem::take(&mut guard.timing),
            guard.presented.take(),
            std::mem::take(&mut guard.ui_widgets),
        )
    }
}

impl Drop for McpToolBridge {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(handle) = self.handle.take() {
            handle.abort();
        }
    }
}

fn generate_bearer_token() -> String {
    let bytes: [u8; 32] = rand::random();
    let mut out = String::with_capacity(64);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn is_authorized(headers: &HeaderMap, expected: &str) -> bool {
    let Some(header) = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let Some(token) = header
        .strip_prefix("Bearer ")
        .or_else(|| header.strip_prefix("bearer "))
    else {
        return false;
    };
    constant_time_eq(token.trim().as_bytes(), expected.as_bytes())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0_u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

async fn handle_mcp_rpc(
    State(state): State<BridgeState>,
    headers: HeaderMap,
    body: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
) -> Response {
    if !is_authorized(&headers, &state.bearer_token) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32001, "message": "Unauthorized" }
            })),
        )
            .into_response();
    }

    let Json(req) = match body {
        Ok(json) => json,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Invalid JSON: {err}") }
                })),
            )
                .into_response();
        }
    };

    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    match method {
        "notifications/initialized" | "notifications/cancelled" => {
            StatusCode::ACCEPTED.into_response()
        }
        "initialize" => Json(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": "2025-03-26",
                "capabilities": {
                    "tools": {}
                },
                "serverInfo": {
                    "name": "rushdino",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }
        }))
        .into_response(),
        "ping" => Json(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {}
        }))
        .into_response(),
        "tools/list" => {
            let tools: Vec<Value> = state
                .allowed_tools
                .iter()
                .map(|def| {
                    json!({
                        "name": def.name,
                        "description": def.description,
                        "inputSchema": def.parameters,
                    })
                })
                .collect();
            Json(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "tools": tools
                }
            }))
            .into_response()
        }
        "tools/call" => {
            let tool_name = params
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if !state.allowed_tools.iter().any(|def| def.name == tool_name) {
                return Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{
                            "type": "text",
                            "text": format!("Tool '{tool_name}' is not available in this turn.")
                        }],
                        "isError": true
                    }
                }))
                .into_response();
            }

            let arguments = params
                .get("arguments")
                .cloned()
                .filter(|v| !v.is_null())
                .unwrap_or_else(|| json!({}));

            let mut context = state.exec_ctx.clone();
            if context.turn_provider.is_none() {
                context.turn_provider = Some(state.provider.clone());
            }
            let invocation = ToolInvocation {
                call_id: format!("mcp-{}", Uuid::new_v4()),
                tool_name: tool_name.to_owned(),
                arguments,
                context,
            };

            let outcome = crate::tracing::scope::within(
                state.trace.as_ref(),
                execute_invocation(
                    invocation,
                    state.registry.clone(),
                    state.base_taint.clone(),
                    state.event_tx.clone(),
                    state.observer.clone(),
                    state.redactor.clone(),
                ),
            )
            .await;

            let call_id = outcome.invocation.call_id;
            let executed_name = outcome.invocation.tool_name;
            let executed_args = outcome.invocation.arguments;
            let kind = outcome.failure_kind.filter(|_| outcome.is_error);
            let span_id = crate::tracing::hooks::note_tool_call(
                state.trace.as_ref(),
                &executed_name,
                &executed_args,
                &outcome.output,
                outcome.duration_ms,
                kind.as_deref(),
            );
            if let (Some(observer), Some(obs_id)) = (&state.observer, outcome.observer_id) {
                observer.store.link_span(&obs_id, span_id.as_deref()).await;
            }
            let payload = if outcome.is_error {
                format!("[tool_error:{executed_name}] {}", outcome.output)
            } else {
                outcome.output
            };

            {
                let mut guard = state.stats.lock().unwrap_or_else(|e| e.into_inner());
                if !outcome.is_error && executed_name == "send_user" {
                    if let Some(rich) = outcome.presented {
                        for block in &rich.blocks {
                            if matches!(block, RichContentBlock::UiWidget { .. }) {
                                guard.ui_widgets.push(block.clone());
                            }
                        }
                        guard.presented = Some(rich);
                        crate::react_loop::note_send_user(&state.sent_reply, &executed_args);
                    }
                } else if !outcome.is_error && executed_name == "render_ui" {
                    if let Some(rich) = outcome.presented {
                        for block in rich.blocks {
                            if matches!(block, RichContentBlock::UiWidget { .. }) {
                                guard.ui_widgets.push(block);
                            }
                        }
                    }
                }
                guard.timing.push(ToolTimingRecord {
                    tool_call_id: call_id,
                    tool_name: executed_name,
                    arguments: executed_args,
                    result: payload.clone(),
                    is_error: outcome.is_error,
                    duration_ms: outcome.duration_ms,
                    span_id,
                });
            }

            Json(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": [{
                        "type": "text",
                        "text": payload
                    }],
                    "isError": outcome.is_error
                }
            }))
            .into_response()
        }
        _ => Json(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": -32601,
                "message": format!("Method not found: {method}")
            }
        }))
        .into_response(),
    }
}

#[cfg(test)]
#[path = "mcp_bridge_tests.rs"]
mod tests;
