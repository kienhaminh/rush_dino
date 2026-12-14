//! Runtime Server guardrail & execution orchestrator (Layer 4):
//! runs a single [`ToolInvocation`] with abort checks, metrics observation, prompt-injection
//! argument scanning, explicit context passing, panic catching, timeouts, and presentation validation.

use std::sync::Arc;
use std::time::Instant;

use futures::FutureExt;
use rushdino_common::{AppError, RichContent};
use rushdino_security::taint::TaintLevel;
use tokio::sync::mpsc;

use crate::{
    engine::present_message::PresentMessageResult,
    react_loop::StreamingEvent,
    tool_call_metrics::{StartedInvocation, ToolCallObserver, ToolFailure, NOT_CONFIGURED},
    tool_contract::ToolInvocation,
    tool_registry::ToolRegistry,
};

pub(crate) struct ExecutionOutcome {
    pub invocation: ToolInvocation,
    pub output: String,
    pub is_error: bool,
    pub duration_ms: i64,
    pub failure_kind: Option<String>,
    pub observer_id: Option<String>,
    pub presented: Option<RichContent>,
}

// Keep the live model exchange intact. Observers and conversation history
// receive metadata only, including when the tool returns a prior read on retry.
pub(crate) fn strip_space_content(name: &str, args: &mut serde_json::Value) {
    if name == "space" {
        if let Some(fields) = args.as_object_mut() {
            fields.remove("content");
        }
    }
}
fn observable_args(call: &ToolInvocation) -> serde_json::Value {
    let mut args = call.arguments.clone();
    strip_space_content(&call.tool_name, &mut args);
    args
}
fn may_read(name: &str, args: &serde_json::Value) -> bool {
    name == "space"
        && matches!(
            args.get("action").and_then(|a| a.as_str()),
            Some("local_job_status" | "read_file" | "enqueue_local_read")
        )
}
pub(crate) fn observable_result<'a>(call: &ToolInvocation, result: &'a str) -> &'a str {
    if may_read(&call.tool_name, &call.arguments) && result.contains("text:") {
        "Desktop file contents omitted"
    } else {
        result
    }
}

pub(crate) fn space_reads(
    messages: &[rushdino_common::models::Message],
) -> std::collections::HashSet<&str> {
    messages
        .iter()
        .flat_map(|m| m.tool_calls.iter().flatten())
        .filter(|c| may_read(&c.name, &c.arguments))
        .map(|c| c.id.as_str())
        .collect()
}

pub(crate) fn strip_space_history(messages: &mut [rushdino_common::models::Message]) {
    let reads: std::collections::HashSet<String> = space_reads(messages)
        .into_iter()
        .map(str::to_owned)
        .collect();
    for m in messages {
        if m.role == rushdino_common::models::Role::Tool
            && reads.contains(&m.id)
            && m.content.contains("text:")
        {
            m.content = "Desktop file contents omitted".into();
        }
        for call in m.tool_calls.iter_mut().flatten() {
            strip_space_content(&call.name, &mut call.arguments);
        }
        for block in m.anthropic_content.iter_mut().flatten() {
            if block["type"] == "tool_use" && block["name"] == "space" {
                strip_space_content("space", &mut block["input"]);
            }
        }
    }
}

pub(crate) async fn execute_invocation(
    mut invocation: ToolInvocation,
    registry: Arc<ToolRegistry>,
    base_taint: TaintLevel,
    event_tx: Option<mpsc::Sender<StreamingEvent>>,
    observer: Option<ToolCallObserver>,
    redactor: Option<Arc<rushdino_security::SecretRedactor>>,
) -> ExecutionOutcome {
    invocation.context.background_process_allowed = registry.background_process_available();
    invocation.context.tool_call_id = Some(invocation.call_id.clone());
    if let Err(error) = crate::runtime::check_active_execution(Some(&invocation.context)).await {
        return ExecutionOutcome {
            invocation,
            output: error.to_string(),
            is_error: true,
            duration_ms: 0,
            failure_kind: Some("aborted".to_owned()),
            observer_id: None,
            presented: None,
        };
    }

    let args_str = invocation.arguments.to_string();
    let argument_taint = crate::action_review::screen_arguments(
        &invocation.arguments,
        &args_str,
        redactor.as_deref(),
    );
    let call_summary = rushdino_common::models::ToolCall {
        id: invocation.call_id.clone(),
        name: invocation.tool_name.clone(),
        arguments: if argument_taint.is_ok() {
            observable_args(&invocation)
        } else {
            serde_json::Value::Null
        },
    };
    let observer_handle: Option<StartedInvocation> = if let Some(observer) = &observer {
        observer.start(&call_summary).await
    } else {
        None
    };
    let activity = registry.activity().started(
        &invocation.context,
        &invocation.call_id,
        &invocation.tool_name,
        &call_summary.arguments,
    );

    let (output, is_error, duration_ms, failure, presented) = match argument_taint {
        Ok(taint) => {
            run_guarded(
                &invocation,
                &registry,
                base_taint.max(taint),
                &args_str,
                event_tx.as_ref(),
                redactor.as_deref(),
            )
            .await
        }
        Err(reason) => {
            tracing::warn!(tool = %invocation.tool_name, reason, "action blocked before execution");
            emit_tool_end(event_tx.as_ref(), &invocation, reason, true).await;
            (
                reason.into(),
                true,
                0,
                Some(ToolFailure::new("security_block", true)),
                None,
            )
        }
    };
    if let Some(ticket) = &activity {
        registry.activity().finished(ticket, is_error);
    }

    let observer_id = if let Some(observer) = &observer {
        observer
            .finish(
                observer_handle,
                observable_result(&invocation, &output),
                duration_ms,
                failure.as_ref(),
            )
            .await
    } else {
        None
    };

    ExecutionOutcome {
        invocation,
        output,
        is_error,
        duration_ms,
        failure_kind: failure.map(|f| f.kind.to_owned()),
        observer_id,
        presented,
    }
}

async fn run_guarded(
    invocation: &ToolInvocation,
    registry: &ToolRegistry,
    effective_taint: TaintLevel,
    args_str: &str,
    event_tx: Option<&mpsc::Sender<StreamingEvent>>,
    redactor: Option<&rushdino_security::SecretRedactor>,
) -> (String, bool, i64, Option<ToolFailure>, Option<RichContent>) {
    let provisional_routine = crate::agent_loops::is_provisional_context(&invocation.context);
    let action = invocation
        .arguments
        .get("action")
        .and_then(serde_json::Value::as_str);
    let publishes_or_delegates = match invocation.tool_name.as_str() {
        "message_agent" | "channel_react" | "channel_profile" | "channel_schedule"
        | "send_user" | "request_user_input" => true,
        "channel_send" => [
            "channel_id",
            "text",
            "caption",
            "media",
            "buttons",
            "pin_message_id",
            "unpin_message_id",
        ]
        .iter()
        .any(|key| {
            invocation
                .arguments
                .get(key)
                .is_some_and(|value| !value.is_null())
        }),
        "group_chat" => !matches!(action, Some("get" | "list")),
        "team_tasks" => matches!(
            action,
            Some("dispatch" | "request_work" | "wait_for" | "cancel_wait")
        ),
        "background_process" => action == Some("start"),
        "bash" => {
            invocation.arguments["process"]["action"] == "start"
                || !invocation.arguments["async_after_ms"].is_null()
        }
        _ => false,
    };
    if provisional_routine && publishes_or_delegates {
        let message = "This action is unavailable while a routine result is provisional; complete the routine without starting asynchronous work or publishing messages.";
        emit_tool_end(event_tx, invocation, message, true).await;
        return (
            message.to_owned(),
            true,
            0,
            Some(ToolFailure::new("action_blocked", true)),
            None,
        );
    }
    let visible;
    let args_str = if invocation.tool_name == "space" {
        visible = observable_args(invocation).to_string();
        visible.as_str()
    } else {
        args_str
    };
    let redacted_args = || match redactor {
        Some(redactor) => redactor.redact(args_str),
        None => args_str.to_owned(),
    };
    if invocation.tool_name.is_empty() {
        tracing::warn!(
            id = %invocation.call_id,
            args = %redacted_args(),
            "skipping tool call with empty name — likely a malformed provider response"
        );
        return (
            "tool call skipped: empty tool name".to_owned(),
            true,
            0,
            Some(ToolFailure::new("invalid_arguments", false)),
            None,
        );
    }

    if effective_taint >= TaintLevel::Malicious {
        tracing::warn!(
            tool = %invocation.tool_name,
            "blocking tool execution: malicious taint level in arguments"
        );
        let msg = "tool execution blocked: high-confidence prompt injection detected in arguments"
            .to_owned();
        emit_tool_end(event_tx, invocation, &msg, true).await;
        return (
            msg,
            true,
            0,
            Some(ToolFailure::new("security_block", true)),
            None,
        );
    }

    if effective_taint >= TaintLevel::Suspicious {
        tracing::warn!(
            tool = %invocation.tool_name,
            "suspicious taint in tool arguments; executing with caution"
        );
    }

    let Some(tool) = registry.get(&invocation.tool_name) else {
        tracing::warn!(tool = %invocation.tool_name, "tool call failed: tool not found");
        let kind = if registry.is_disabled(&invocation.tool_name) {
            "disabled_tool"
        } else {
            "unknown_tool"
        };
        let msg = "tool not found".to_owned();
        emit_tool_end(event_tx, invocation, &msg, true).await;
        return (
            msg,
            true,
            0,
            Some(ToolFailure::new(kind, kind == "disabled_tool")),
            None,
        );
    };

    if let Err(reason) = crate::action_review::check_scope(tool.as_ref(), invocation).await {
        emit_tool_end(event_tx, invocation, reason, true).await;
        return (
            reason.into(),
            true,
            0,
            Some(ToolFailure::new("action_blocked", true)),
            None,
        );
    }

    tracing::info!(
        tool = %invocation.tool_name,
        args = %redacted_args(),
        "tool call started"
    );
    emit_event(
        event_tx,
        StreamingEvent::ToolStart {
            tool_call_id: invocation.call_id.clone(),
            tool_name: invocation.tool_name.clone(),
            args: observable_args(invocation),
        },
    )
    .await;

    let start = Instant::now();
    let execution = std::panic::AssertUnwindSafe(
        tool.execute_with_context(&invocation.context, invocation.arguments.clone()),
    )
    .catch_unwind();
    let finished = match tool.timeout() {
        Some(limit) => tokio::time::timeout(limit, execution)
            .await
            .map_err(|_| limit),
        None => Ok(execution.await),
    };
    let (mut output, mut is_error, mut failure) = match finished {
        Ok(Ok(Ok(value))) => (value, false, None),
        Ok(Ok(Err(err))) => {
            let failure = ToolFailure::from_error(&err);
            let output = match err {
                AppError::ProviderFailed(failure) => failure.message,
                AppError::Refused {
                    code: NOT_CONFIGURED,
                    message,
                    ..
                } => message,
                err => err.to_string(),
            };
            (output, true, Some(failure))
        }
        Ok(Err(panic)) => {
            let message = format!(
                "`{}` panicked: {}",
                invocation.tool_name,
                panic_message(&*panic)
            );
            tracing::error!(tool = %invocation.tool_name, %message, "tool call panicked");
            (message, true, Some(ToolFailure::new("crashed", false)))
        }
        Err(limit) => {
            let message = format!(
                "`{}` did not finish within {}s",
                invocation.tool_name,
                limit.as_secs()
            );
            (message, true, Some(ToolFailure::new("timeout", false)))
        }
    };
    let duration_ms = start.elapsed().as_millis() as i64;
    let mut presented = None;
    if !is_error && invocation.tool_name == "send_user" {
        match PresentMessageResult::decode(&output) {
            Ok(Some(envelope)) => {
                output = envelope.output;
                presented = Some(envelope.rich_content);
            }
            Ok(None) => {
                if let Ok(rich_content) = RichContent::from_tool_value(&invocation.arguments) {
                    presented = Some(rich_content);
                }
            }
            Err(error) => {
                tracing::error!(%error, "message tool returned an invalid presentation result");
                output = "message presentation could not be validated".to_owned();
                is_error = true;
                failure = Some(ToolFailure::new("invalid_arguments", false));
            }
        }
    }

    if !is_error && !crate::tools::computer::is_client(&invocation.arguments) {
        if let Some(note) = registry
            .repo_context()
            .note(
                &invocation.tool_name,
                &invocation.arguments,
                &invocation.context,
            )
            .await
        {
            output.push_str(&note);
        }
    }

    if let Some(redactor) = redactor {
        output = redactor.redact(&output);
    }
    if !is_error && tool.returns_outside_content(&invocation.arguments) {
        invocation
            .context
            .source_reads
            .record_outside(&invocation.tool_name);
        output = rushdino_security::spotlight::wrap(&invocation.tool_name, &output);
    }

    tracing::info!(
        tool = %invocation.tool_name,
        is_error = is_error,
        duration_ms = duration_ms,
        result = %observable_result(invocation,&output).chars().take(200).collect::<String>(),
        "tool call finished"
    );
    emit_tool_end(event_tx, invocation, &output, is_error).await;
    (output, is_error, duration_ms, failure, presented)
}

async fn emit_event(event_tx: Option<&mpsc::Sender<StreamingEvent>>, event: StreamingEvent) {
    if let Some(tx) = event_tx {
        let _ = tx.send(event).await;
    }
}

async fn emit_tool_end(
    event_tx: Option<&mpsc::Sender<StreamingEvent>>,
    invocation: &ToolInvocation,
    result: &str,
    is_error: bool,
) {
    emit_event(
        event_tx,
        StreamingEvent::ToolEnd {
            tool_call_id: invocation.call_id.clone(),
            tool_name: invocation.tool_name.clone(),
            result: observable_result(invocation, result).to_owned(),
            is_error,
        },
    )
    .await;
}

fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|message| (*message).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "the tool panicked".to_owned())
}
