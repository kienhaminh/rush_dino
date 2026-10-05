use std::sync::Arc;
use std::time::Instant;

use chrono::Utc;
use futures::{future::join_all, FutureExt};
use uuid::Uuid;

use rushdino_common::{
    models::{Message, Role, ToolCall},
    AppError, Result, RichContent,
};
use rushdino_providers::{
    types::{ChatChunk, ChatRequest, ChatResponse, Usage},
    Provider,
};
use tokio::sync::mpsc;

use rushdino_security::{taint::TaintLevel, validation::scan_prompt_injection};

use crate::{
    compaction::{compact_messages, needs_compaction},
    context::estimate_tokens,
    engine::AgentConfig,
    react_loop_guard::TurnGuard,
    tool_registry::{SessionToolContext, ToolRegistry},
    tools::plan::with_tool_call_id,
};

fn tool_task_index(messages: &[Message]) -> Option<usize> {
    messages
        .iter()
        .rposition(|message| message.role == Role::User && message.is_ephemeral != Some(true))
        .or_else(|| {
            messages.iter().rposition(|message| {
                message.role == Role::User
                    && !message.content.starts_with("[runtime context — ephemeral]")
            })
        })
}

fn tool_selection_query(messages: &[Message]) -> Option<&str> {
    tool_task_index(messages).map(|index| messages[index].content.as_str())
}

fn tool_assessment_task(messages: &[Message]) -> String {
    let Some(index) = tool_task_index(messages) else {
        return String::new();
    };
    let mut task = messages[index].content.clone();
    let mut context: Vec<_> = messages[..index]
        .iter()
        .rev()
        .filter(|message| {
            matches!(message.role, Role::User | Role::Assistant)
                && message.is_ephemeral != Some(true)
                && !message.content.is_empty()
        })
        .take(4)
        .map(|message| {
            let role = if message.role == Role::User {
                "User"
            } else {
                "Assistant"
            };
            format!("{role}: {}", message.content)
        })
        .collect();
    if !context.is_empty() {
        context.reverse();
        task.push_str("\n\nRecent conversation context:\n");
        task.push_str(&context.join("\n"));
    }
    task
}

/// Timing data for a single tool execution, returned from the react loop for persistence.
#[derive(Debug, Clone)]
pub struct ToolTimingRecord {
    /// The tool call ID — used as message_id in tool_logs (matches the Tool role message id).
    pub tool_call_id: String,
    pub tool_name: String,
    pub arguments: serde_json::Value,
    pub result: String,
    pub is_error: bool,
    pub duration_ms: i64,
    pub span_id: Option<String>,
}

/// Compute the minimum taint level for tool arguments based on the conversation messages.
///
/// Any user message makes the baseline at least `UserInput`, because the LLM's tool calls
/// are influenced by whatever the user sent.
fn compute_base_taint(messages: &[Message]) -> TaintLevel {
    if messages.iter().any(|m| m.role == Role::User) {
        TaintLevel::UserInput
    } else {
        TaintLevel::Clean
    }
}

#[derive(Debug, Clone)]
pub enum StreamingEvent {
    ChatChunk(ChatChunk),
    AssistantReset,
    ToolStart {
        tool_call_id: String,
        tool_name: String,
        args: serde_json::Value,
    },
    ToolEnd {
        tool_call_id: String,
        tool_name: String,
        result: String,
        is_error: bool,
    },
}

#[allow(clippy::too_many_arguments)]
pub async fn run_react_loop(
    provider: Arc<Provider>,
    registry: Arc<ToolRegistry>,
    session_ctx: Arc<SessionToolContext>,
    mut messages: Vec<Message>,
    config: &AgentConfig,
    event_tx: Option<mpsc::Sender<StreamingEvent>>,
    trace_id: Option<&str>,
    trace: Option<&std::sync::Arc<crate::tracing::TraceContext>>,
) -> Result<(ChatResponse, Vec<Message>, Vec<ToolTimingRecord>)> {
    let (registry, session_ctx) = session_ctx.for_turn(&registry);
    if config.tool_selection == rushdino_common::config::ToolSelection::Jev {
        if let Some(query) = tool_selection_query(&messages) {
            session_ctx.select_tools_for_turn(query).await;
        }
    }
    let registry = Arc::new(registry);
    let session_ctx = Arc::new(session_ctx);
    let mut tool_observer =
        session_ctx.tool_observer(&tool_assessment_task(&messages), &provider, config, trace);
    let mut last = None;
    let mut total_usage: Option<Usage> = None;
    let mut last_presented_content: Option<RichContent> = None;
    let mut all_timing: Vec<ToolTimingRecord> = Vec::new();
    let mut guard = TurnGuard::new(config.repeated_tool_calls);

    for iteration in 0..config.max_iterations {
        if needs_compaction(&messages, config.max_context_tokens, &config.compaction) {
            messages = crate::tracing::scope::within(
                trace,
                compact_messages(
                    &provider,
                    messages,
                    config.max_context_tokens,
                    &config.compaction,
                ),
            )
            .await;
        }
        // --- Context size log (observability) ---
        let context_tokens_estimate: usize =
            messages.iter().map(|m| estimate_tokens(&m.content)).sum();
        tracing::info!(
            trace_id = trace_id.unwrap_or("none"),
            context_tokens_estimate = context_tokens_estimate,
            message_count = messages.len(),
            "llm_call_context_size"
        );
        // ----------------------------------------
        let request = build_chat_request(messages.clone(), &session_ctx, config, &guard);
        let call = crate::tracing::LlmCall::start(
            &request,
            crate::tracing::purpose::of_iteration(iteration),
        );
        let response = crate::spend::chat(&provider, request).await;
        crate::tracing::hooks::note_llm_call(trace, &call, &response);
        let response = response?;
        let iteration_usage = response.usage.clone().unwrap_or_else(|| {
            estimate_turn_usage(&messages, &response.content, &response.tool_calls)
        });
        accumulate_usage(&mut total_usage, &iteration_usage);
        let mut response = response;
        response.usage = Some(iteration_usage);

        if response.tool_calls.is_empty() {
            finalize_response_content(&mut response, last_presented_content.take());
            let assistant_message = Message {
                rich_content: response.rich_content.clone(),
                ..Message::new(
                    Uuid::new_v4().to_string(),
                    Role::Assistant,
                    response.content.clone(),
                )
            };
            messages.push(assistant_message);
            crate::project_checkpoint::flush(&messages).await?;
            response.usage = total_usage.clone();
            return Ok((response, messages, all_timing));
        }

        let assistant_message = Message {
            tool_calls: Some(response.tool_calls.clone()).filter(|x| !x.is_empty()),
            ..Message::new(
                Uuid::new_v4().to_string(),
                Role::Assistant,
                response.content.clone(),
            )
        };
        messages.push(assistant_message);
        crate::project_checkpoint::flush(&messages).await?;

        if let Some(observer) = tool_observer.as_mut() {
            session_ctx.refresh_tool_observer(observer);
        }
        let base_taint = compute_base_taint(&messages);
        let (rich_content, timing) = append_tool_outputs(
            &mut messages,
            registry.clone(),
            response.tool_calls.clone(),
            base_taint,
            event_tx.as_ref(),
            &mut guard,
            trace,
            tool_observer.as_ref(),
            Some(provider.clone()),
        )
        .await;
        crate::project_checkpoint::flush(&messages).await?;
        all_timing.extend(timing);
        if let Some(rc) = rich_content {
            last_presented_content = Some(rc);
        }

        last = Some(response);
        if guard.stalled() {
            break;
        }

        // Throttle between iterations to prevent rapid-fire tool cycling.
        if config.turn_delay_ms > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(config.turn_delay_ms)).await;
        }
    }

    // Max iterations or a loop stall — make one final no-tools call so the model can
    // summarise what it has done and give the user a coherent response.
    // The persisted conversation history means the user can continue with a follow-up.
    last.ok_or_else(|| AppError::Agent("empty ReAct execution".to_owned()))?;
    note_wrap_up_reason(trace, &guard);

    let mut wrap_up_request = build_chat_request(messages.clone(), &session_ctx, config, &guard);
    wrap_up_request.tools = None; // force text response, no more tool calls

    // --- Context size log (observability) ---
    let context_tokens_estimate: usize = messages.iter().map(|m| estimate_tokens(&m.content)).sum();
    tracing::info!(
        trace_id = trace_id.unwrap_or("none"),
        context_tokens_estimate = context_tokens_estimate,
        message_count = messages.len(),
        "llm_call_context_size"
    );
    // ----------------------------------------
    let wrap_up_call = crate::tracing::LlmCall::wrap_up(&wrap_up_request);
    let wrap_up_result = crate::spend::chat(&provider, wrap_up_request).await;
    crate::tracing::hooks::note_llm_call(trace, &wrap_up_call, &wrap_up_result);
    let mut response = wrap_up_result?;
    let wrap_up_usage = response
        .usage
        .clone()
        .unwrap_or_else(|| estimate_turn_usage(&messages, &response.content, &[]));
    accumulate_usage(&mut total_usage, &wrap_up_usage);
    response.usage = total_usage.clone();

    finalize_response_content(&mut response, last_presented_content.take());
    messages.push(Message {
        id: Uuid::new_v4().to_string(),
        role: Role::Assistant,
        content: response.content.clone(),
        tool_calls: None,
        rich_content: response.rich_content.clone(),
        thinking: None,
        trace_id: None,
        cache_breakpoint: None,
        is_ephemeral: None,
        system_layers: None,
        created_at: Utc::now(),
    });
    crate::project_checkpoint::flush(&messages).await?;
    Ok((response, messages, all_timing))
}

#[allow(clippy::too_many_arguments)]
pub async fn run_react_loop_streaming(
    provider: Arc<Provider>,
    registry: Arc<ToolRegistry>,
    session_ctx: Arc<SessionToolContext>,
    mut messages: Vec<Message>,
    config: &AgentConfig,
    event_tx: mpsc::Sender<StreamingEvent>,
    trace_id: Option<&str>,
    trace: Option<&std::sync::Arc<crate::tracing::TraceContext>>,
) -> Result<(ChatResponse, Vec<Message>, Vec<ToolTimingRecord>)> {
    let (registry, session_ctx) = session_ctx.for_turn(&registry);
    if config.tool_selection == rushdino_common::config::ToolSelection::Jev {
        if let Some(query) = tool_selection_query(&messages) {
            session_ctx.select_tools_for_turn(query).await;
        }
    }
    let registry = Arc::new(registry);
    let session_ctx = Arc::new(session_ctx);
    let mut tool_observer =
        session_ctx.tool_observer(&tool_assessment_task(&messages), &provider, config, trace);
    let mut last = None;
    let mut total_usage: Option<Usage> = None;
    let mut last_presented_content: Option<RichContent> = None;
    let mut all_timing: Vec<ToolTimingRecord> = Vec::new();
    let mut guard = TurnGuard::new(config.repeated_tool_calls);

    for iteration in 0..config.max_iterations {
        if needs_compaction(&messages, config.max_context_tokens, &config.compaction) {
            messages = crate::tracing::scope::within(
                trace,
                compact_messages(
                    &provider,
                    messages,
                    config.max_context_tokens,
                    &config.compaction,
                ),
            )
            .await;
        }
        // --- Context size log (observability) ---
        let context_tokens_estimate: usize =
            messages.iter().map(|m| estimate_tokens(&m.content)).sum();
        tracing::info!(
            trace_id = trace_id.unwrap_or("none"),
            context_tokens_estimate = context_tokens_estimate,
            message_count = messages.len(),
            "llm_call_context_size"
        );
        // ----------------------------------------
        let request = build_chat_request(messages.clone(), &session_ctx, config, &guard);
        let call = crate::tracing::LlmCall::start(
            &request,
            crate::tracing::purpose::of_iteration(iteration),
        );
        let mut stream = match crate::spend::stream_chat(&provider, request).await {
            Ok(stream) => stream,
            Err(err) => {
                crate::tracing::hooks::note_llm_failure(trace, &call, &err);
                return Err(err);
            }
        };

        let mut content = String::new();
        let mut thinking = String::new();
        let mut tool_calls: Vec<ToolCall> = Vec::new();
        let mut emitted_text = false;
        // Timing captured from the done chunk.
        let mut stream_ttft_ms: Option<i64> = None;
        let mut stream_total_ms: Option<i64> = None;
        let mut stream_usage: Option<Usage> = None;

        while let Some(chunk) = stream.recv().await {
            if let Some(failure) = chunk.error {
                let err = AppError::ProviderFailed(failure);
                crate::tracing::hooks::note_llm_failure(trace, &call, &err);
                return Err(err);
            }
            if !chunk.tool_calls.is_empty() {
                if emitted_text {
                    emitted_text = false;
                    content.clear();
                    let _ = event_tx.send(StreamingEvent::AssistantReset).await;
                }
                tool_calls.extend(chunk.tool_calls);
            }

            // Forward thinking delta before text delta and accumulate for persistence
            if let Some(thinking_delta) = chunk.thinking_delta {
                thinking.push_str(&thinking_delta);
                let _ = event_tx
                    .send(StreamingEvent::ChatChunk(ChatChunk {
                        delta: String::new(),
                        tool_calls: Vec::new(),
                        done: false,
                        usage: None,
                        thinking_delta: Some(thinking_delta),
                        total_ms: None,
                        ttft_ms: None,
                        error: None,
                    }))
                    .await;
            }

            if !chunk.delta.is_empty() && tool_calls.is_empty() {
                emitted_text = true;
                content.push_str(&chunk.delta);
                let _ = event_tx
                    .send(StreamingEvent::ChatChunk(ChatChunk {
                        delta: chunk.delta,
                        tool_calls: Vec::new(),
                        done: false,
                        usage: None,
                        thinking_delta: None,
                        total_ms: None,
                        ttft_ms: None,
                        error: None,
                    }))
                    .await;
            }

            if chunk.done {
                stream_ttft_ms = chunk.ttft_ms;
                stream_total_ms = chunk.total_ms;
                stream_usage = chunk.usage;
                break;
            }
        }

        let iteration_usage = stream_usage
            .clone()
            .unwrap_or_else(|| estimate_turn_usage(&messages, &content, &tool_calls));
        crate::tracing::hooks::note_llm_ok(
            trace,
            &call,
            &ChatResponse {
                content: content.clone(),
                tool_calls: tool_calls.clone(),
                rich_content: None,
                usage: Some(iteration_usage.clone()),
                finish_reason: "tool_calls".to_owned(),
                total_ms: stream_total_ms,
                ttft_ms: stream_ttft_ms,
            },
            stream_usage.as_ref(),
        );
        accumulate_usage(&mut total_usage, &iteration_usage);

        if tool_calls.is_empty() {
            let mut final_response = ChatResponse {
                content,
                tool_calls: Vec::new(),
                rich_content: None,
                usage: total_usage.clone(),
                finish_reason: "stop".to_owned(),
                ttft_ms: stream_ttft_ms,
                total_ms: stream_total_ms,
            };
            finalize_response_content(&mut final_response, last_presented_content.take());
            messages.push(Message {
                id: Uuid::new_v4().to_string(),
                role: Role::Assistant,
                content: final_response.content.clone(),
                tool_calls: None,
                rich_content: final_response.rich_content.clone(),
                thinking: if thinking.is_empty() {
                    None
                } else {
                    Some(thinking)
                },
                trace_id: None,
                cache_breakpoint: None,
                is_ephemeral: None,
                system_layers: None,
                created_at: Utc::now(),
            });
            let _ = event_tx
                .send(StreamingEvent::ChatChunk(ChatChunk {
                    delta: String::new(),
                    tool_calls: Vec::new(),
                    done: true,
                    usage: None,
                    thinking_delta: None,
                    total_ms: None,
                    ttft_ms: None,
                    error: None,
                }))
                .await;
            return Ok((final_response, messages, all_timing));
        }

        let response = ChatResponse {
            content,
            tool_calls: tool_calls.clone(),
            rich_content: None,
            usage: Some(iteration_usage),
            finish_reason: "tool_calls".to_owned(),
            ttft_ms: stream_ttft_ms,
            total_ms: stream_total_ms,
        };

        messages.push(Message {
            id: Uuid::new_v4().to_string(),
            role: Role::Assistant,
            content: response.content.clone(),
            tool_calls: Some(tool_calls),
            rich_content: None,
            thinking: if thinking.is_empty() {
                None
            } else {
                Some(thinking)
            },
            trace_id: None,
            cache_breakpoint: None,
            is_ephemeral: None,
            system_layers: None,
            created_at: Utc::now(),
        });

        if let Some(observer) = tool_observer.as_mut() {
            session_ctx.refresh_tool_observer(observer);
        }
        let base_taint = compute_base_taint(&messages);
        let (rich_content, timing) = append_tool_outputs(
            &mut messages,
            registry.clone(),
            response.tool_calls.clone(),
            base_taint,
            Some(&event_tx),
            &mut guard,
            trace,
            tool_observer.as_ref(),
            Some(provider.clone()),
        )
        .await;
        all_timing.extend(timing);
        if let Some(rc) = rich_content {
            last_presented_content = Some(rc);
        }
        last = Some(response);
        if guard.stalled() {
            break;
        }

        if config.turn_delay_ms > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(config.turn_delay_ms)).await;
        }
    }

    // Max iterations or a loop stall — make one final no-tools call so the model can
    // summarise what it has done and stream a coherent response to the user.
    // The persisted conversation history means the user can continue with a follow-up.
    last.ok_or_else(|| AppError::Agent("empty ReAct execution".to_owned()))?;
    note_wrap_up_reason(trace, &guard);

    let mut wrap_up_request = build_chat_request(messages.clone(), &session_ctx, config, &guard);
    wrap_up_request.tools = None; // force text response, no more tool calls

    // --- Context size log (observability) ---
    let context_tokens_estimate: usize = messages.iter().map(|m| estimate_tokens(&m.content)).sum();
    tracing::info!(
        trace_id = trace_id.unwrap_or("none"),
        context_tokens_estimate = context_tokens_estimate,
        message_count = messages.len(),
        "llm_call_context_size"
    );
    // ----------------------------------------
    let wrap_up_call = crate::tracing::LlmCall::wrap_up(&wrap_up_request);
    let mut stream = match crate::spend::stream_chat(&provider, wrap_up_request).await {
        Ok(stream) => stream,
        Err(err) => {
            crate::tracing::hooks::note_llm_failure(trace, &wrap_up_call, &err);
            return Err(err);
        }
    };
    let mut content = String::new();
    let mut wrap_up_thinking = String::new();
    let mut wrap_up_ttft_ms: Option<i64> = None;
    let mut wrap_up_total_ms: Option<i64> = None;
    let mut wrap_up_stream_usage: Option<Usage> = None;

    while let Some(chunk) = stream.recv().await {
        if let Some(failure) = chunk.error {
            let err = AppError::ProviderFailed(failure);
            crate::tracing::hooks::note_llm_failure(trace, &wrap_up_call, &err);
            return Err(err);
        }
        if let Some(thinking_delta) = chunk.thinking_delta {
            wrap_up_thinking.push_str(&thinking_delta);
            let _ = event_tx
                .send(StreamingEvent::ChatChunk(ChatChunk {
                    delta: String::new(),
                    tool_calls: Vec::new(),
                    done: false,
                    usage: None,
                    thinking_delta: Some(thinking_delta),
                    total_ms: None,
                    ttft_ms: None,
                    error: None,
                }))
                .await;
        }
        if !chunk.delta.is_empty() {
            content.push_str(&chunk.delta);
            let _ = event_tx
                .send(StreamingEvent::ChatChunk(ChatChunk {
                    delta: chunk.delta,
                    tool_calls: Vec::new(),
                    done: false,
                    usage: None,
                    thinking_delta: None,
                    total_ms: None,
                    ttft_ms: None,
                    error: None,
                }))
                .await;
        }
        if chunk.done {
            wrap_up_ttft_ms = chunk.ttft_ms;
            wrap_up_total_ms = chunk.total_ms;
            wrap_up_stream_usage = chunk.usage;
            break;
        }
    }

    let wrap_up_usage = wrap_up_stream_usage
        .clone()
        .unwrap_or_else(|| estimate_turn_usage(&messages, &content, &[]));
    crate::tracing::hooks::note_llm_ok(
        trace,
        &wrap_up_call,
        &ChatResponse {
            content: content.clone(),
            tool_calls: Vec::new(),
            rich_content: None,
            usage: Some(wrap_up_usage.clone()),
            finish_reason: "stop".to_owned(),
            total_ms: wrap_up_total_ms,
            ttft_ms: wrap_up_ttft_ms,
        },
        wrap_up_stream_usage.as_ref(),
    );
    accumulate_usage(&mut total_usage, &wrap_up_usage);

    let mut final_response = ChatResponse {
        content,
        tool_calls: Vec::new(),
        rich_content: None,
        usage: total_usage.clone(),
        finish_reason: "stop".to_owned(),
        ttft_ms: wrap_up_ttft_ms,
        total_ms: wrap_up_total_ms,
    };
    finalize_response_content(&mut final_response, last_presented_content.take());
    messages.push(Message {
        id: Uuid::new_v4().to_string(),
        role: Role::Assistant,
        content: final_response.content.clone(),
        tool_calls: None,
        rich_content: final_response.rich_content.clone(),
        thinking: if wrap_up_thinking.is_empty() {
            None
        } else {
            Some(wrap_up_thinking)
        },
        trace_id: None,
        cache_breakpoint: None,
        is_ephemeral: None,
        system_layers: None,
        created_at: Utc::now(),
    });
    let _ = event_tx
        .send(StreamingEvent::ChatChunk(ChatChunk {
            delta: String::new(),
            tool_calls: Vec::new(),
            done: true,
            usage: None,
            thinking_delta: None,
            total_ms: None,
            ttft_ms: None,
            error: None,
        }))
        .await;
    Ok((final_response, messages, all_timing))
}

fn note_wrap_up_reason(trace: Option<&Arc<crate::tracing::TraceContext>>, guard: &TurnGuard) {
    if let Some(trace) = trace {
        let reason = if guard.stalled() {
            "loopStall"
        } else {
            "maxIterationsReached"
        };
        trace.set_attribute(reason, serde_json::Value::Bool(true));
    }
}

fn finalize_response_content(response: &mut ChatResponse, presented_content: Option<RichContent>) {
    let rich_content =
        presented_content.unwrap_or_else(|| RichContent::from_markdown(response.content.clone()));
    response.content = rich_content.fallback_text.clone();
    response.rich_content = Some(rich_content);
}

fn build_chat_request(
    messages: Vec<Message>,
    session_ctx: &SessionToolContext,
    config: &AgentConfig,
    guard: &TurnGuard,
) -> ChatRequest {
    let tools = {
        let mut defs = session_ctx.active_definitions();
        defs.retain(|def| guard.offers(&def.name));
        if defs.is_empty() {
            None
        } else {
            Some(defs)
        }
    };
    let mut req = ChatRequest {
        messages,
        tools,
        temperature: Some(0.2),
        max_tokens: Some(8192),
        model: config.model_override.clone(),
        thinking_level: Some(config.thinking_level.clone()),
        prompt_cache_key: None,
        system_layers: None,
    };
    crate::prompt_cache::prepare_chat_request(&mut req);
    crate::runtime_context::add_current_time(&mut req);
    req
}

fn accumulate_usage(total: &mut Option<Usage>, usage: &Usage) {
    let context_tokens = Some(usage.prompt_tokens.saturating_add(usage.completion_tokens));
    match total {
        Some(current) => {
            current.prompt_tokens = current.prompt_tokens.saturating_add(usage.prompt_tokens);
            current.completion_tokens = current
                .completion_tokens
                .saturating_add(usage.completion_tokens);
            current.total_tokens = current.total_tokens.saturating_add(usage.total_tokens);
            current.cache_read_tokens =
                add_reported(current.cache_read_tokens, usage.cache_read_tokens);
            current.cache_write_tokens =
                add_reported(current.cache_write_tokens, usage.cache_write_tokens);
            current.context_tokens = context_tokens;
        }
        None => {
            *total = Some(Usage {
                context_tokens,
                ..usage.clone()
            });
        }
    }
}

fn add_reported(a: Option<u32>, b: Option<u32>) -> Option<u32> {
    match (a, b) {
        (None, None) => None,
        _ => Some(a.unwrap_or(0).saturating_add(b.unwrap_or(0))),
    }
}

fn estimate_turn_usage(messages: &[Message], content: &str, tool_calls: &[ToolCall]) -> Usage {
    let prompt_tokens = messages
        .iter()
        .map(|message| estimate_tokens(&message.content) as u32)
        .sum::<u32>();
    let tool_call_tokens = tool_calls
        .iter()
        .map(estimate_tool_call_tokens)
        .sum::<u32>();
    let completion_tokens = (estimate_tokens(content) as u32).saturating_add(tool_call_tokens);

    Usage {
        prompt_tokens,
        completion_tokens,
        total_tokens: prompt_tokens.saturating_add(completion_tokens),
        ..Usage::default()
    }
}

fn estimate_tool_call_tokens(call: &ToolCall) -> u32 {
    let arguments = serde_json::to_string(&call.arguments).unwrap_or_default();
    let rendered = format!("{} {}", call.name, arguments);
    estimate_tokens(&rendered) as u32
}

#[allow(clippy::too_many_arguments)]
async fn append_tool_outputs(
    messages: &mut Vec<Message>,
    registry: Arc<ToolRegistry>,
    calls: Vec<ToolCall>,
    base_taint: TaintLevel,
    event_tx: Option<&mpsc::Sender<StreamingEvent>>,
    guard: &mut TurnGuard,
    trace: Option<&std::sync::Arc<crate::tracing::TraceContext>>,
    observer: Option<&crate::tool_call_metrics::ToolCallObserver>,
    provider: Option<Arc<Provider>>,
) -> (Option<RichContent>, Vec<ToolTimingRecord>) {
    let mut refused: Vec<(ToolCall, crate::react_loop_guard::Refusal)> = Vec::new();
    let mut allowed: Vec<ToolCall> = Vec::new();

    for call in calls {
        let max_per_turn = registry
            .get(&call.name)
            .and_then(|tool| tool.max_calls_per_turn());
        match guard.refusal(&call, max_per_turn) {
            Some(refusal) => refused.push((call, refusal)),
            None => allowed.push(call),
        }
    }

    let concurrency_safe: Vec<bool> = allowed
        .iter()
        .map(|call| {
            registry
                .get(&call.name)
                .is_some_and(|tool| tool.concurrency_safe())
        })
        .collect();
    let futures = allowed.into_iter().map(|call| {
        let registry = registry.clone();
        let provider = provider.clone();
        let base_taint = base_taint.clone();
        let event_tx = event_tx.cloned();
        let observer = observer.cloned();
        async move {
            let invocation = if let Some(observer) = &observer {
                observer.start(&call).await
            } else {
                None
            };
            let outcome = async move {
                if call.name.is_empty() {
                    tracing::warn!(
                        id = %call.id,
                        args = %serde_json::to_string(&call.arguments).unwrap_or_default(),
                        "skipping tool call with empty name — likely a malformed provider response"
                    );
                    return (
                        call,
                        "tool call skipped: empty tool name".to_owned(),
                        true,
                        0i64,
                        Some(crate::tool_call_metrics::ToolFailure::new(
                            "invalid_arguments",
                            false,
                        )),
                    );
                }

                tracing::info!(
                    tool = %call.name,
                    args = %serde_json::to_string(&call.arguments).unwrap_or_default(),
                    "tool call started"
                );
                if let Some(event_tx) = event_tx.as_ref() {
                    let _ = event_tx
                        .send(StreamingEvent::ToolStart {
                            tool_call_id: call.id.clone(),
                            tool_name: call.name.clone(),
                            args: call.arguments.clone(),
                        })
                        .await;
                }

                // Scan tool arguments for injected content that may have been smuggled
                // through tool outputs or adversarially crafted user input.
                let args_str = serde_json::to_string(&call.arguments).unwrap_or_default();
                let scan = scan_prompt_injection(&args_str);
                let effective_taint = base_taint.max(scan.taint);

                if effective_taint >= TaintLevel::Malicious {
                    tracing::warn!(
                        tool = %call.name,
                        score = scan.score,
                        "blocking tool execution: malicious taint level in arguments"
                    );
                    let result = (
                    call,
                    "tool execution blocked: high-confidence prompt injection detected in arguments"
                        .to_owned(),
                    true,
                    0i64,
                    Some(crate::tool_call_metrics::ToolFailure::new("security_block", true)),
                );
                    if let Some(event_tx) = event_tx.as_ref() {
                        let _ = event_tx
                            .send(StreamingEvent::ToolEnd {
                                tool_call_id: result.0.id.clone(),
                                tool_name: result.0.name.clone(),
                                result: result.1.clone(),
                                is_error: result.2,
                            })
                            .await;
                    }
                    return result;
                }

                if effective_taint >= TaintLevel::Suspicious {
                    tracing::warn!(
                        tool = %call.name,
                        score = scan.score,
                        "suspicious taint in tool arguments; executing with caution"
                    );
                }

                if let Some(tool) = registry.get(&call.name) {
                    let start = Instant::now();
                    let execution = std::panic::AssertUnwindSafe(with_tool_call_id(
                        call.id.clone(),
                        crate::model_choice::with_provider(
                            provider,
                            tool.execute(call.arguments.clone()),
                        ),
                    ))
                    .catch_unwind();
                    let finished = match tool.timeout() {
                        Some(limit) => tokio::time::timeout(limit, execution)
                            .await
                            .map_err(|_| limit),
                        None => Ok(execution.await),
                    };
                    let result = match finished {
                        Ok(Ok(Ok(value))) => (call, value, false, None),
                        Ok(Ok(Err(err))) => {
                            let failure = crate::tool_call_metrics::ToolFailure::from_error(&err);
                            let output = match err {
                                AppError::ProviderFailed(failure) => failure.message,
                                AppError::Refused {
                                    code: crate::tool_call_metrics::NOT_CONFIGURED,
                                    message,
                                    ..
                                } => message,
                                err => err.to_string(),
                            };
                            (call, output, true, Some(failure))
                        }
                        Ok(Err(panic)) => {
                            let message =
                                format!("`{}` panicked: {}", call.name, panic_message(&*panic));
                            tracing::error!(tool = %call.name, %message, "tool call panicked");
                            let failure =
                                crate::tool_call_metrics::ToolFailure::new("crashed", false);
                            (call, message, true, Some(failure))
                        }
                        Err(limit) => {
                            let message = format!(
                                "`{}` did not finish within {}s",
                                call.name,
                                limit.as_secs()
                            );
                            let failure =
                                crate::tool_call_metrics::ToolFailure::new("timeout", false);
                            (call, message, true, Some(failure))
                        }
                    };
                    let duration_ms = start.elapsed().as_millis() as i64;
                    tracing::info!(
                        tool = %result.0.name,
                        is_error = result.2,
                        duration_ms = duration_ms,
                        result = %result.1.chars().take(200).collect::<String>(),
                        "tool call finished"
                    );
                    if let Some(event_tx) = event_tx.as_ref() {
                        let _ = event_tx
                            .send(StreamingEvent::ToolEnd {
                                tool_call_id: result.0.id.clone(),
                                tool_name: result.0.name.clone(),
                                result: result.1.clone(),
                                is_error: result.2,
                            })
                            .await;
                    }
                    (result.0, result.1, result.2, duration_ms, result.3)
                } else {
                    tracing::warn!(tool = %call.name, "tool call failed: tool not found");
                    let kind = if registry.is_disabled(&call.name) {
                        "disabled_tool"
                    } else {
                        "unknown_tool"
                    };
                    let result = (
                        call,
                        "tool not found".to_owned(),
                        true,
                        0i64,
                        Some(crate::tool_call_metrics::ToolFailure::new(
                            kind,
                            kind == "disabled_tool",
                        )),
                    );
                    if let Some(event_tx) = event_tx.as_ref() {
                        let _ = event_tx
                            .send(StreamingEvent::ToolEnd {
                                tool_call_id: result.0.id.clone(),
                                tool_name: result.0.name.clone(),
                                result: result.1.clone(),
                                is_error: result.2,
                            })
                            .await;
                    }
                    result
                }
            }
            .await;
            let invocation_id = if let Some(observer) = &observer {
                observer
                    .finish(invocation, &outcome.1, outcome.3, outcome.4.as_ref())
                    .await
            } else {
                None
            };
            let kind = outcome.4.map(|failure| failure.kind);
            (
                outcome.0,
                outcome.1,
                outcome.2,
                outcome.3,
                kind,
                invocation_id,
            )
        }
    });

    let mut presented_content = None;
    let mut timing_records: Vec<ToolTimingRecord> = Vec::new();

    // Append refused tool results first.
    for (call, refusal) in &refused {
        let msg = &refusal.message;
        let failure =
            crate::tool_call_metrics::ToolFailure::new(refusal.kind, refusal.kind != "loop_stall");
        let invocation_id = if let Some(observer) = observer {
            let invocation = observer.start(call).await;
            observer.finish(invocation, msg, 0, Some(&failure)).await
        } else {
            None
        };
        tracing::info!(tool = %call.name, kind = failure.kind, "tool call refused");
        if let Some(tx) = event_tx {
            let _ = tx
                .send(StreamingEvent::ToolStart {
                    tool_call_id: call.id.clone(),
                    tool_name: call.name.clone(),
                    args: call.arguments.clone(),
                })
                .await;
            let _ = tx
                .send(StreamingEvent::ToolEnd {
                    tool_call_id: call.id.clone(),
                    tool_name: call.name.clone(),
                    result: msg.clone(),
                    is_error: true,
                })
                .await;
        }
        let error_payload = format!("[tool_error:{}] {msg}", call.name);
        let span_id = crate::tracing::hooks::note_tool_call(
            trace,
            &call.name,
            &call.arguments,
            &error_payload,
            0,
            Some(refusal.kind),
        );
        if let (Some(observer), Some(id)) = (observer, invocation_id) {
            observer.store.link_span(&id, span_id.as_deref()).await;
        }
        timing_records.push(ToolTimingRecord {
            tool_call_id: call.id.clone(),
            tool_name: call.name.clone(),
            arguments: call.arguments.clone(),
            result: error_payload.clone(),
            is_error: true,
            duration_ms: 0,
            span_id,
        });
        messages.push(Message::new(call.id.clone(), Role::Tool, error_payload));
    }

    // Append normally executed tool results.
    for (call, output, is_error, duration_ms, kind, invocation_id) in
        crate::tracing::scope::within(trace, run_in_call_order(futures, concurrency_safe)).await
    {
        let kind = kind.filter(|_| is_error);
        if !is_error && call.name == "message" {
            if let Ok(rich_content) = RichContent::from_tool_value(&call.arguments) {
                presented_content = Some(rich_content);
            }
        }
        let span_id = crate::tracing::hooks::note_tool_call(
            trace,
            &call.name,
            &call.arguments,
            &output,
            duration_ms,
            kind,
        );
        if let (Some(observer), Some(id)) = (observer, invocation_id) {
            observer.store.link_span(&id, span_id.as_deref()).await;
        }
        let payload = match kind {
            Some(kind) => {
                guard.record_failure(&call.name, kind);
                match crate::tool_call_metrics::next_step(kind) {
                    Some(step) => {
                        format!("[tool_error:{}] {kind}: {output}\nNext: {step}", call.name)
                    }
                    None => format!("[tool_error:{}] {output}", call.name),
                }
            }
            None if is_error => format!("[tool_error:{}] {output}", call.name),
            None => output,
        };
        timing_records.push(ToolTimingRecord {
            tool_call_id: call.id.clone(),
            tool_name: call.name.clone(),
            arguments: call.arguments.clone(),
            result: payload.clone(),
            is_error,
            duration_ms,
            span_id,
        });
        messages.push(Message::new(call.id.clone(), Role::Tool, payload));
    }

    (presented_content, timing_records)
}

fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|message| (*message).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "the tool panicked".to_owned())
}

/// Runs adjacent concurrency-safe calls together and every other call alone, in order.
async fn run_in_call_order<F: std::future::Future>(
    futures: impl IntoIterator<Item = F>,
    concurrency_safe: Vec<bool>,
) -> Vec<F::Output> {
    let mut outputs = Vec::new();
    let mut batch = Vec::new();
    for (future, safe) in futures.into_iter().zip(concurrency_safe) {
        if safe {
            batch.push(future);
            continue;
        }
        outputs.extend(join_all(std::mem::take(&mut batch)).await);
        outputs.push(future.await);
    }
    outputs.extend(join_all(batch).await);
    outputs
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use chrono::Utc;
    use serde_json::json;

    use rushdino_common::models::Role;
    use rushdino_security::taint::TaintLevel;

    use super::{
        accumulate_usage, append_tool_outputs, estimate_turn_usage, Message, ToolCall, Usage,
    };
    use crate::{
        react_loop_guard::TurnGuard, tool_registry::ToolRegistry,
        tools::present_message::PresentMessageTool,
    };

    #[test]
    fn context_token_estimate_is_sum_of_message_char_counts_divided_by_4() {
        use crate::context::estimate_tokens;

        let messages = [
            Message {
                id: "1".to_owned(),
                role: Role::System,
                content: "a".repeat(400), // 400 chars → 100 tokens
                tool_calls: None,
                rich_content: None,
                thinking: None,
                trace_id: None,
                cache_breakpoint: None,
                is_ephemeral: None,
                system_layers: None,
                created_at: Utc::now(),
            },
            Message {
                id: "2".to_owned(),
                role: Role::User,
                content: "b".repeat(200), // 200 chars → 50 tokens
                tool_calls: None,
                rich_content: None,
                thinking: None,
                trace_id: None,
                cache_breakpoint: None,
                is_ephemeral: None,
                system_layers: None,
                created_at: Utc::now(),
            },
        ];

        let token_estimate: usize = messages.iter().map(|m| estimate_tokens(&m.content)).sum();
        assert_eq!(token_estimate, 150);
    }

    #[test]
    fn accumulates_usage_across_iterations() {
        let mut total = None;
        accumulate_usage(
            &mut total,
            &Usage {
                prompt_tokens: 10,
                completion_tokens: 5,
                total_tokens: 15,
                ..Usage::default()
            },
        );
        accumulate_usage(
            &mut total,
            &Usage {
                prompt_tokens: 20,
                completion_tokens: 8,
                total_tokens: 28,
                ..Usage::default()
            },
        );

        let total = total.expect("usage should be accumulated");
        assert_eq!(total.prompt_tokens, 30);
        assert_eq!(total.completion_tokens, 13);
        assert_eq!(total.total_tokens, 43);
    }

    #[test]
    fn estimates_turn_usage_from_messages_and_tool_calls() {
        let messages = vec![
            Message {
                id: "1".to_owned(),
                role: Role::System,
                content: "system prompt".to_owned(),
                tool_calls: None,
                rich_content: None,
                thinking: None,
                trace_id: None,
                cache_breakpoint: None,
                is_ephemeral: None,
                system_layers: None,
                created_at: Utc::now(),
            },
            Message {
                id: "2".to_owned(),
                role: Role::User,
                content: "user prompt".to_owned(),
                tool_calls: None,
                rich_content: None,
                thinking: None,
                trace_id: None,
                cache_breakpoint: None,
                is_ephemeral: None,
                system_layers: None,
                created_at: Utc::now(),
            },
        ];
        let tool_calls = vec![ToolCall {
            id: "call-1".to_owned(),
            name: "search".to_owned(),
            arguments: json!({ "q": "metrics" }),
        }];

        let usage = estimate_turn_usage(&messages, "assistant output", &tool_calls);
        assert!(usage.prompt_tokens > 0);
        assert!(usage.completion_tokens > 0);
        assert_eq!(
            usage.total_tokens,
            usage.prompt_tokens + usage.completion_tokens
        );
    }

    #[tokio::test]
    async fn last_present_message_call_wins() {
        let registry = ToolRegistry::new();
        registry.register(PresentMessageTool::new());

        let mut messages = Vec::new();
        let (rich_content, _timing) = append_tool_outputs(
            &mut messages,
            Arc::new(registry),
            vec![
                ToolCall {
                    id: "call-1".to_owned(),
                    name: "message".to_owned(),
                    arguments: json!({
                        "fallbackText": "First",
                        "blocks": [
                            {
                                "type": "formatted_text",
                                "text": "First",
                                "format": "plain_text"
                            }
                        ]
                    }),
                },
                ToolCall {
                    id: "call-2".to_owned(),
                    name: "message".to_owned(),
                    arguments: json!({
                        "fallbackText": "Second",
                        "blocks": [
                            {
                                "type": "formatted_text",
                                "text": "Second",
                                "format": "plain_text"
                            }
                        ]
                    }),
                },
            ],
            TaintLevel::Clean,
            None,
            &mut TurnGuard::new(0),
            None,
            None,
            None,
        )
        .await;
        let rich_content =
            rich_content.expect("present_message should capture the last rich payload");

        assert_eq!(rich_content.fallback_text, "Second");
        assert_eq!(messages.len(), 2);
        assert!(messages.iter().all(|message| message.role == Role::Tool));
    }

    struct Scripted {
        name: &'static str,
        timeout: Option<std::time::Duration>,
    }

    #[async_trait::async_trait]
    impl crate::tool_registry::Tool for Scripted {
        fn name(&self) -> &str {
            self.name
        }
        fn description(&self) -> &str {
            "scripted"
        }
        fn parameters(&self) -> serde_json::Value {
            json!({"type": "object"})
        }
        fn timeout(&self) -> Option<std::time::Duration> {
            self.timeout
        }
        async fn execute(&self, _args: serde_json::Value) -> rushdino_common::Result<String> {
            match self.name {
                "boom" => panic!("kaboom"),
                "stuck" => {
                    tokio::time::sleep(std::time::Duration::from_secs(600)).await;
                    Ok("never".to_owned())
                }
                _ => {
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    Ok("fine".to_owned())
                }
            }
        }
    }

    // Failure modes: a panic unwinds through the batch and ends the turn; a hung
    // call with a limit never returns; a call without a limit is cut off; the
    // failure reaches the model under another call's id; calls after it never run.
    #[tokio::test]
    async fn panicking_and_hung_tools_become_tool_errors() {
        let registry = ToolRegistry::new();
        for (name, timeout) in [
            ("boom", None),
            ("stuck", Some(std::time::Duration::from_millis(50))),
            ("patient", None),
        ] {
            registry.register(Scripted { name, timeout });
        }
        let calls: Vec<ToolCall> = ["boom", "stuck", "patient"]
            .into_iter()
            .map(|name| ToolCall {
                id: format!("call-{name}"),
                name: name.to_owned(),
                arguments: json!({}),
            })
            .collect();

        let mut messages = Vec::new();
        let started = std::time::Instant::now();
        let (_, timing) = append_tool_outputs(
            &mut messages,
            Arc::new(registry),
            calls,
            TaintLevel::Clean,
            None,
            &mut TurnGuard::new(0),
            None,
            None,
            None,
        )
        .await;

        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        let by_id: HashMap<&str, &str> = messages
            .iter()
            .map(|message| (message.id.as_str(), message.content.as_str()))
            .collect();
        assert!(
            by_id["call-boom"]
                .starts_with("[tool_error:boom] crashed: `boom` panicked: kaboom\nNext: "),
            "{by_id:?}"
        );
        assert!(
            by_id["call-stuck"]
                .starts_with("[tool_error:stuck] timeout: `stuck` did not finish within"),
            "{by_id:?}"
        );
        assert_eq!(by_id["call-patient"], "fine");
        let errors: Vec<bool> = timing.iter().map(|record| record.is_error).collect();
        assert_eq!(errors, [true, true, false]);
    }
}
