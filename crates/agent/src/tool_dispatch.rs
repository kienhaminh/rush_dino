use std::sync::Arc;
use std::time::Instant;

use futures::{future::join_all, FutureExt};
use rushdino_common::{
    models::{Message, Role, ToolCall},
    AppError, RichContent,
};
use rushdino_providers::Provider;
use rushdino_security::{taint::TaintLevel, validation::scan_prompt_injection};
use tokio::sync::mpsc;

use crate::{
    react_loop::StreamingEvent, react_loop_guard::TurnGuard, tool_registry::ToolRegistry,
    tools::present_message::PresentMessageResult,
};

/// Timing data for a single tool execution, returned from the react loop for persistence.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ToolTimingRecord {
    /// The tool call ID, matching the Tool role message ID.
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
pub(crate) fn compute_base_taint(messages: &[Message]) -> TaintLevel {
    if messages.iter().any(|m| m.role == Role::User) {
        TaintLevel::UserInput
    } else {
        TaintLevel::Clean
    }
}

pub(crate) struct DispatchContext<'a> {
    pub registry: Arc<ToolRegistry>,
    pub base_taint: TaintLevel,
    pub events: Option<&'a mpsc::Sender<StreamingEvent>>,
    pub guard: &'a mut TurnGuard,
    pub trace: Option<&'a Arc<crate::tracing::TraceContext>>,
    pub observer: Option<&'a crate::tool_call_metrics::ToolCallObserver>,
    pub provider: Option<Arc<Provider>>,
}

pub(crate) struct DispatchOutcome {
    /// One `Role::Tool` message per call: refusals first, then executed calls in call order.
    pub messages: Vec<Message>,
    /// The last successful `message` or `send_user` payload in this batch.
    pub presented: Option<RichContent>,
    pub timing: Vec<ToolTimingRecord>,
}

pub(crate) async fn dispatch_tool_calls(
    calls: Vec<ToolCall>,
    ctx: DispatchContext<'_>,
) -> DispatchOutcome {
    let DispatchContext {
        registry,
        base_taint,
        events: event_tx,
        guard,
        trace,
        observer,
        provider,
    } = ctx;
    let mut messages = Vec::new();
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

    let durable = crate::approval_checkpoint::current().is_some();
    let concurrency_safe: Vec<bool> = allowed
        .iter()
        .map(|call| {
            let safe = registry
                .get(&call.name)
                .is_some_and(|tool| tool.concurrency_safe());
            // A recoverable turn runs only teammate message dispatches together.
            // Every other tool stays in call order (ADR 0093).
            if durable {
                call.name == "message_agent"
            } else {
                safe
            }
        })
        .collect();
    let futures = allowed.into_iter().enumerate().map(|(ordinal, call)| {
        let registry = registry.clone();
        let provider = provider.clone();
        let base_taint = base_taint.clone();
        let event_tx = event_tx.cloned();
        let observer = observer.cloned();
        let key = ordinal.to_string();
        async move {
            crate::approval_checkpoint::with_call_key(key.clone(), async move {
            if let Some(cached) = crate::approval_checkpoint::recorded_result(&key) {
                if let Ok((output, is_error, duration, presented, kind)) = serde_json::from_value::<(String, bool, i64, Option<RichContent>, Option<String>)>(cached) {
                    return (call, output, is_error, duration, kind, None, presented);
                }
            }
            if let Err(error) = crate::runtime::check_active_execution().await {
                return (call, error.to_string(), true, 0, Some("aborted".to_owned()), None, None);
            }
            if crate::approval_checkpoint::current().is_some()
                && !crate::approval_checkpoint::resume_tool(&call.name, &key).await
            {
                let unknown = crate::approval_checkpoint::UNKNOWN_EFFECT.to_owned();
                crate::approval_checkpoint::note_completed(
                    &key,
                    serde_json::json!([unknown, true, 0, null, "unknown"]),
                );
                let _ = crate::approval_checkpoint::flush().await;
                return (call, unknown, true, 0, Some("unknown".to_owned()), None, None);
            }
            if crate::approval_checkpoint::current()
                .is_some_and(|frame| frame["react"]["started"].get(&key).is_none())
            {
                crate::approval_checkpoint::note_started(&key);
                if !crate::approval_checkpoint::is_reread(&call.name) {
                    let _ = crate::approval_checkpoint::flush().await;
                }
            }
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
                        None,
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
                    None,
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
                    let mcp_guard = if registry.is_mcp_tool(&call.name) {
                        registry.guard()
                    } else {
                        None
                    };
                    let execution = std::panic::AssertUnwindSafe(
                        crate::model_choice::with_provider(
                            provider,
                            crate::approval_review::within_call(call.id.clone(), async {
                                if let Some(guard) = mcp_guard {
                                    let context =
                                        crate::runtime_context::current_tool_execution_context();
                                    let agent = context
                                        .as_ref()
                                        .map_or("main", |ctx| ctx.actor_id.as_str());
                                    let oversight =
                                        context.as_ref().and_then(|ctx| ctx.oversight);
                                    let chat =
                                        context.as_ref().and_then(crate::danger::Chat::of);
                                    guard
                                        .authorize_tool_action(
                                            chat.as_ref(),
                                            agent,
                                            oversight,
                                            &format!("mcp {}", call.name),
                                            "calls an external MCP tool while this bot has approve oversight",
                                        )
                                        .await?;
                                }
                                tool.execute(call.arguments.clone()).await
                            }),
                        ),
                    )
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
                    let (call, mut output, mut is_error, mut failure) = result;
                    let mut presented = None;
                    if !is_error && matches!(call.name.as_str(), "message" | "send_user") {
                        match PresentMessageResult::decode(&output) {
                            Ok(Some(envelope)) => {
                                output = envelope.output;
                                presented = Some(envelope.rich_content);
                            }
                            Ok(None) => {
                                if let Ok(rich_content) =
                                    RichContent::from_tool_value(&call.arguments)
                                {
                                    presented = Some(rich_content);
                                }
                            }
                            Err(error) => {
                                tracing::error!(%error, "message tool returned an invalid presentation result");
                                output = "message presentation could not be validated".to_owned();
                                is_error = true;
                                failure = Some(crate::tool_call_metrics::ToolFailure::new(
                                    "invalid_arguments",
                                    false,
                                ));
                            }
                        }
                    }
                    tracing::info!(
                        tool = %call.name,
                        is_error = is_error,
                        duration_ms = duration_ms,
                        result = %output.chars().take(200).collect::<String>(),
                        "tool call finished"
                    );
                    if let Some(event_tx) = event_tx.as_ref() {
                        let _ = event_tx
                            .send(StreamingEvent::ToolEnd {
                                tool_call_id: call.id.clone(),
                                tool_name: call.name.clone(),
                                result: output.clone(),
                                is_error,
                            })
                            .await;
                    }
                    (call, output, is_error, duration_ms, failure, presented)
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
                        None,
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
            let kind = outcome.4.map(|failure| failure.kind.to_owned());
            if crate::approval_checkpoint::current().is_some() {
                crate::approval_checkpoint::note_completed(
                    &key,
                    serde_json::json!([outcome.1, outcome.2, outcome.3, outcome.5, kind]),
                );
                let _ = crate::approval_checkpoint::flush().await;
            }
            (
                outcome.0,
                outcome.1,
                outcome.2,
                outcome.3,
                kind,
                invocation_id,
                outcome.5,
            )
            }).await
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
    for (call, output, is_error, duration_ms, kind, invocation_id, presented) in
        crate::tracing::scope::within(trace, run_in_call_order(futures, concurrency_safe)).await
    {
        let kind = kind.filter(|_| is_error);
        if !is_error && matches!(call.name.as_str(), "message" | "send_user") {
            if let Some(rich_content) = presented {
                presented_content = Some(rich_content);
            }
        }
        let span_id = crate::tracing::hooks::note_tool_call(
            trace,
            &call.name,
            &call.arguments,
            &output,
            duration_ms,
            kind.as_deref(),
        );
        if let (Some(observer), Some(id)) = (observer, invocation_id) {
            observer.store.link_span(&id, span_id.as_deref()).await;
        }
        let payload = match kind.as_deref() {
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

    DispatchOutcome {
        messages,
        presented: presented_content,
        timing: timing_records,
    }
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
#[path = "tool_dispatch_tests.rs"]
mod tests;
