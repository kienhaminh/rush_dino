//! Tool router (Layer 3): turns model tool calls into typed [`ToolInvocation`]s, enforces
//! per-turn call limits via [`TurnGuard`], schedules concurrency-safe batches vs ordered
//! sequential calls, and records traces/metrics via [`crate::tool_orchestrator`].

use std::sync::Arc;

use futures::future::join_all;
use rushdino_common::{
    models::{Message, Role, ToolCall, UserAttachment},
    rich_content::RichContentBlock,
    RichContent,
};
use rushdino_providers::Provider;
use rushdino_security::taint::TaintLevel;
use tokio::sync::mpsc;

use crate::{
    react_loop::StreamingEvent, react_loop_guard::TurnGuard, runtime_context::ToolExecutionContext,
    tool_contract::ToolInvocation, tool_orchestrator::execute_invocation,
    tool_registry::ToolRegistry,
};

pub(crate) const MAX_TOOL_IMAGES: usize = 4;
const MAX_TOOL_AUDIO_CLIPS: usize = 4;

/// Whether a call may put a picture in the model's view.
pub(crate) fn shows_picture(tool: &str, arguments: &serde_json::Value) -> bool {
    match tool {
        "view_image" | "preview_html" | "context_source" => true,
        "browser" => arguments["action"] == "screenshot",
        "space" => arguments["action"] == "view_page",
        "video" => matches!(arguments["action"].as_str(), Some("look" | "review_joins")),
        _ => false,
    }
}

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
    pub exec_ctx: &'a ToolExecutionContext,
    /// The conversation the model saw before these calls: the sources a send to other people is
    /// checked against.
    pub history: &'a [Message],
}

pub(crate) struct DispatchOutcome {
    /// One `Role::Tool` message per call: refusals first, then executed calls in call order.
    pub messages: Vec<Message>,
    /// The last successful `send_user` payload in this batch.
    pub presented: Option<RichContent>,
    /// Any `UiWidget` blocks produced by `render_ui` calls in this batch.
    pub ui_widgets: Vec<RichContentBlock>,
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
        exec_ctx,
        history,
    } = ctx;
    let mut messages = Vec::new();
    let mut refused: Vec<(ToolCall, crate::react_loop_guard::Refusal)> = Vec::new();
    let mut allowed: Vec<ToolCall> = Vec::new();
    let mut evidence: Option<String> = None;

    // A final sent before a sibling create cannot be recalled after the batch commits.
    let creates_work = calls
        .iter()
        .any(|c| c.name == "tasks" && c.arguments["action"] == "create");
    for mut call in calls {
        if creates_work && call.name == "send_user" && call.arguments["final"] == true {
            refused.push((
                call,
                crate::react_loop_guard::Refusal {
                    kind: "conflicting_delivery",
                    message: "Wait for task creation to finish before closing the request.".into(),
                },
            ));
            continue;
        }
        let tool = registry.get(&call.name);
        let max_per_turn = tool.as_ref().and_then(|tool| tool.max_calls_per_turn());
        let is_status_poll = tool
            .as_ref()
            .is_some_and(|tool| tool.is_status_poll(&call.arguments));
        if let Some(refusal) = guard.refusal(&call, max_per_turn, is_status_poll) {
            refused.push((call, refusal));
            continue;
        }
        if call.name == "send_user" {
            let runtime_home = rushdino_common::init::default_home_dir();
            let user_home = crate::safety::link_check::env_user_home();
            let check_local_disk = exec_ctx.active_runtime().is_none();
            if let Some(raw_text) = call.arguments.get("text").and_then(|v| v.as_str()) {
                let normalized = crate::safety::link_check::normalize_links(
                    raw_text,
                    Some(&runtime_home),
                    user_home.as_deref(),
                );
                if normalized != raw_text {
                    call.arguments["text"] = serde_json::Value::String(normalized);
                }
            }
            let mut broken = if let Some(text) = call.arguments.get("text").and_then(|v| v.as_str())
            {
                crate::safety::link_check::check_links(
                    text,
                    exec_ctx.run_pool.as_deref(),
                    Some(&runtime_home),
                    check_local_disk,
                )
                .await
            } else {
                Vec::new()
            };
            if let Some(ui_text) = call.arguments.get("ui").and_then(|v| v.as_str()) {
                broken.extend(
                    crate::safety::link_check::check_ui_links(
                        ui_text,
                        exec_ctx.run_pool.as_deref(),
                        Some(&runtime_home),
                        check_local_disk,
                    )
                    .await,
                );
            }
            if let Some(refusal) = guard.hold_broken_links(&call.name, &broken) {
                refused.push((call, refusal));
                continue;
            }
        } else if call.name == "render_ui" {
            let runtime_home = rushdino_common::init::default_home_dir();
            let check_local_disk = exec_ctx.active_runtime().is_none();
            let broken = crate::safety::link_check::check_ui_links(
                &call.arguments.to_string(),
                exec_ctx.run_pool.as_deref(),
                Some(&runtime_home),
                check_local_disk,
            )
            .await;
            if let Some(refusal) = guard.hold_broken_links(&call.name, &broken) {
                refused.push((call, refusal));
                continue;
            }
        }
        let outbound = tool
            .as_ref()
            .and_then(|tool| tool.outbound_text(exec_ctx, &call.arguments));
        if let Some(text) = outbound {
            let evidence =
                evidence.get_or_insert_with(|| crate::safety::grounding::evidence(history));
            let unsupported = crate::safety::grounding::unsupported(&text, evidence);
            if let Some(refusal) = guard.hold_unsupported(&call.name, &unsupported) {
                refused.push((call, refusal));
                continue;
            }
        }
        allowed.push(call);
    }

    let redactor = trace
        .map(|trace| trace.store.secret_redactor())
        .or_else(|| observer.map(|observer| observer.store.secret_redactor()));
    let concurrency_safe: Vec<bool> = allowed
        .iter()
        .map(|call| {
            registry
                .get(&call.name)
                .is_some_and(|tool| tool.concurrency_safe_for_args(&call.arguments))
        })
        .collect();
    // Bound the media sent in a single model request. Assign slots in call
    // order before launching tools, independent of their completion order.
    let mut image_slots = MAX_TOOL_IMAGES;
    let mut audio_slots = MAX_TOOL_AUDIO_CLIPS;
    let futures = allowed.into_iter().map(|call| {
        let mut context = exec_ctx.clone();
        if context.turn_provider.is_none() {
            context.turn_provider = provider.clone();
        }
        context.tool_image = if shows_picture(&call.name, &call.arguments)
            && image_slots > 0
            && context
                .turn_provider
                .as_deref()
                .is_some_and(|p| p.supports_tool_images())
        {
            image_slots -= 1;
            Some(Arc::default())
        } else {
            None
        };
        context.tool_audio = if audio_slots > 0
            && call.name == "video"
            && matches!(
                call.arguments["action"].as_str(),
                Some("listen_audio" | "review_joins")
            )
            && context.turn_provider.as_deref().is_some_and(|p| {
                p.supports_tool_audio(context.turn_model.as_deref().unwrap_or_else(|| p.model()))
            }) {
            audio_slots -= 1;
            Some(Arc::default())
        } else {
            None
        };
        let invocation = ToolInvocation {
            call_id: call.id,
            tool_name: call.name,
            arguments: call.arguments,
            context,
        };
        execute_invocation(
            invocation,
            registry.clone(),
            base_taint.clone(),
            event_tx.cloned(),
            observer.cloned(),
            redactor.clone(),
        )
    });

    let mut presented_content = None;
    let mut ui_widgets = Vec::new();
    let mut timing_records: Vec<ToolTimingRecord> = Vec::new();

    // Append refused tool results first.
    for (mut call, refusal) in refused {
        crate::tool_orchestrator::strip_space_content(&call.name, &mut call.arguments);
        let msg = &refusal.message;
        let failure =
            crate::tool_call_metrics::ToolFailure::new(refusal.kind, refusal.kind != "loop_stall");
        let invocation_id = if let Some(observer) = observer {
            let invocation = observer.start(&call).await;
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
    for outcome in
        crate::tracing::scope::within(trace, run_in_call_order(futures, concurrency_safe)).await
    {
        let observed =
            crate::tool_orchestrator::observable_result(&outcome.invocation, &outcome.output);
        let hidden = observed != outcome.output;
        let call_id = outcome.invocation.call_id;
        let tool_name = outcome.invocation.tool_name;
        let mut arguments = outcome.invocation.arguments;
        crate::tool_orchestrator::strip_space_content(&tool_name, &mut arguments);
        let kind = outcome.failure_kind.filter(|_| outcome.is_error);
        if !outcome.is_error && tool_name == "send_user" {
            if let Some(rich_content) = outcome.presented {
                for block in &rich_content.blocks {
                    if matches!(block, RichContentBlock::UiWidget { .. }) {
                        ui_widgets.push(block.clone());
                    }
                }
                presented_content = Some(rich_content);
            }
        } else if !outcome.is_error && tool_name == "render_ui" {
            if let Some(rich_content) = outcome.presented {
                for block in rich_content.blocks {
                    if matches!(block, RichContentBlock::UiWidget { .. }) {
                        ui_widgets.push(block);
                    }
                }
            }
        }
        let span_id = crate::tracing::hooks::note_tool_call(
            trace,
            &tool_name,
            &arguments,
            observed,
            outcome.duration_ms,
            kind.as_deref(),
        );
        if let (Some(observer), Some(id)) = (observer, outcome.observer_id) {
            observer.store.link_span(&id, span_id.as_deref()).await;
        }
        let payload = match kind.as_deref() {
            Some(kind) => {
                guard.record_failure(&tool_name, kind);
                match crate::tool_call_metrics::next_step(kind) {
                    Some(step) => {
                        format!(
                            "[tool_error:{tool_name}] {kind}: {}\nNext: {step}",
                            outcome.output
                        )
                    }
                    None => format!("[tool_error:{tool_name}] {}", outcome.output),
                }
            }
            None if outcome.is_error => format!("[tool_error:{tool_name}] {}", outcome.output),
            None => outcome.output,
        };
        timing_records.push(ToolTimingRecord {
            tool_call_id: call_id.clone(),
            tool_name,
            arguments,
            result: if hidden {
                "Desktop file contents omitted".into()
            } else {
                payload.clone()
            },
            is_error: outcome.is_error,
            duration_ms: outcome.duration_ms,
            span_id,
        });
        let mut message = Message::new(call_id, Role::Tool, payload);
        if !outcome.is_error {
            message.tool_image = outcome
                .invocation
                .context
                .tool_image
                .and_then(|slot| slot.get().cloned());
            if let Some(audio @ UserAttachment::Audio { .. }) = outcome
                .invocation
                .context
                .tool_audio
                .as_ref()
                .and_then(|slot| slot.get())
            {
                message.attachments.push(audio.clone());
            }
        }
        messages.push(message);
    }

    DispatchOutcome {
        messages,
        presented: presented_content,
        ui_widgets,
        timing: timing_records,
    }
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
