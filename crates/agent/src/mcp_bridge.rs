//! Ephemeral per-turn loopback MCP tool bridge for headless CLI turns.
//! Binds exclusively to `127.0.0.1:0`, requires a 256-bit per-turn Bearer token,
//! and executes only the allowed RushDino tools through `tool_orchestrator`.
//! On Main's own turn, each tool result also carries the messages the user sent in the
//! chat since the CLI started (see `crate::steering`).

use std::{
    collections::HashSet,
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
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rushdino_common::{models::Message, rich_content::RichContentBlock, RichContent};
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

/// What the CLI did through the bridge in one call.
#[derive(Default)]
pub(crate) struct BridgeOutcome {
    pub timing: Vec<ToolTimingRecord>,
    pub presented: Option<RichContent>,
    pub ui_widgets: Vec<RichContentBlock>,
    /// The user's messages handed to the CLI inside tool results, in the order sent.
    pub steering: Vec<Message>,
}

/// Wraps each user message added to a tool result; `{message}` is the message.
pub(crate) const STEERING_NOTE: &str =
    include_str!("../../catalog/prompts/recovery/steering-tool-note.md");

/// Same-run operator messages for Main's CLI turn, handed over in tool results.
#[derive(Clone)]
struct BridgeSteering {
    /// Messages already in the turn's transcript.
    known: Arc<HashSet<String>>,
    /// Handed over during this call. The lock also keeps parallel tool calls from handing
    /// the same message over twice.
    delivered: Arc<tokio::sync::Mutex<Vec<Message>>>,
}

impl BridgeSteering {
    async fn take(&self, context: &ToolExecutionContext) -> Vec<Message> {
        let mut delivered = self.delivered.lock().await;
        let seen: HashSet<&str> = self
            .known
            .iter()
            .map(String::as_str)
            .chain(delivered.iter().map(|message| message.id.as_str()))
            .collect();
        let mut pending = match crate::steering::take(context, &seen, false).await {
            Ok(pending) => pending,
            Err(err) => {
                tracing::debug!(%err, "no steering for this tool result");
                Vec::new()
            }
        };
        match crate::steering::take_teammate_deltas(context).await {
            Ok(deltas) => pending.extend(deltas),
            Err(err) => {
                tracing::debug!(%err, "no teammate deltas for this tool result");
            }
        }
        delivered.extend(pending.iter().cloned());
        pending
    }
}

/// `payload` followed by each message the user sent while the CLI worked, and any teammate
/// live updates appended verbatim as non-operator data.
fn with_steering(mut payload: String, messages: &[Message]) -> String {
    for message in messages {
        let text = message.content.trim();
        payload.push_str("\n\n");
        if message.id.starts_with("teammate-delta:") {
            payload.push_str(text);
        } else {
            payload.push_str(&STEERING_NOTE.trim_end().replace("{message}", text));
        }
    }
    payload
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
    steering: Option<BridgeSteering>,
}

pub(crate) struct McpToolBridge {
    endpoint: McpBridgeEndpoint,
    stats: Arc<Mutex<BridgeStats>>,
    steering: Option<BridgeSteering>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    handle: Option<JoinHandle<()>>,
}

impl McpToolBridge {
    #[allow(clippy::too_many_arguments)]
    /// `transcript` holds the ids of the messages the CLI is given; on Main's own turn the
    /// user's other messages of this run reach it in tool results.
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
        transcript: HashSet<String>,
    ) -> rushdino_common::Result<Self> {
        let token = generate_bearer_token();
        let redactor = trace
            .as_ref()
            .map(|t| t.store.secret_redactor())
            .or_else(|| observer.as_ref().map(|o| o.store.secret_redactor()));
        let stats = Arc::new(Mutex::new(BridgeStats::default()));
        let tool_names = allowed_tools.iter().map(|t| t.name.clone()).collect();
        let steering = (crate::steering::steerable(&exec_ctx).is_some()
            || crate::steering::accepts_teammate_deltas(&exec_ctx).is_some())
        .then(|| BridgeSteering {
            known: Arc::new(transcript),
            delivered: Default::default(),
        });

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
            steering: steering.clone(),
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
            steering,
            shutdown_tx: Some(shutdown_tx),
            handle: Some(handle),
        })
    }

    pub(crate) fn endpoint(&self) -> McpBridgeEndpoint {
        self.endpoint.clone()
    }

    pub(crate) async fn close(mut self) -> BridgeOutcome {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(handle) = self.handle.take() {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), handle).await;
        }
        let steering = match &self.steering {
            Some(steering) => std::mem::take(&mut *steering.delivered.lock().await),
            None => Vec::new(),
        };
        let mut guard = self.stats.lock().unwrap_or_else(|e| e.into_inner());
        BridgeOutcome {
            timing: std::mem::take(&mut guard.timing),
            presented: guard.presented.take(),
            ui_widgets: std::mem::take(&mut guard.ui_widgets),
            steering,
        }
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
            let sees = context
                .turn_provider
                .as_deref()
                .is_some_and(Provider::supports_tool_images);
            context.tool_image = (sees && crate::tool_router::shows_picture(tool_name, &arguments))
                .then(Arc::default);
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
            if !outcome.is_error && executed_name == "tasks" && executed_args["action"] == "create"
            {
                if let (Some(pool), Some(run)) = (&state.exec_ctx.run_pool, &state.exec_ctx.run_id)
                {
                    if crate::tasks::TaskStore::new(pool.clone())
                        .has_task_reply(run)
                        .await
                        .unwrap_or(false)
                    {
                        crate::react_loop::suppress_board_draft(&state.sent_reply);
                        if let Some(tx) = &state.event_tx {
                            let _ = tx.send(StreamingEvent::DraftReset).await;
                        }
                    }
                }
            }
            let attached_image = (!outcome.is_error)
                .then(|| {
                    outcome
                        .invocation
                        .context
                        .tool_image
                        .and_then(|slot| slot.get().cloned())
                })
                .flatten();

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
            let payload = match &state.steering {
                Some(steering) => with_steering(payload, &steering.take(&state.exec_ctx).await),
                None => payload,
            };

            // The picture comes first: a Codex model calls tools from code and shows itself one
            // block of the result, which is often the first.
            let mut content = Vec::new();
            if let Some(image) = attached_image {
                content.push(json!({
                    "type": "image",
                    "data": STANDARD.encode(&image.data),
                    "mimeType": image.mime_type,
                }));
            }
            content.push(json!({
                "type": "text",
                "text": payload
            }));

            Json(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": content,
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
