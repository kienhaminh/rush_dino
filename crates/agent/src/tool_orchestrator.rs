//! Runtime Server guardrail & execution orchestrator (Layer 4):
//! runs a single [`ToolInvocation`] with abort checks, metrics observation, prompt-injection
//! argument scanning, explicit context passing, panic catching, timeouts, and presentation validation.

use std::sync::Arc;
use std::time::Instant;

use rushdino_common::RichContent;
use rushdino_security::taint::TaintLevel;
use tokio::sync::mpsc;

use crate::{
    engine::present_message::PresentMessageResult,
    react_loop::StreamingEvent,
    tool_call_metrics::{StartedInvocation, ToolCallObserver, ToolFailure},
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
            fields.remove("edits");
        }
    }
}
fn observable_args(call: &ToolInvocation) -> serde_json::Value {
    let mut args = call.arguments.clone();
    strip_space_content(&call.tool_name, &mut args);
    args
}
fn may_read(name: &str, args: &serde_json::Value) -> bool {
    matches!(
        (name, args.get("action").and_then(|a| a.as_str())),
        (
            "space",
            Some("local_job_status" | "read_file" | "enqueue_local_read")
        ) | ("video", Some("transcribe"))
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

fn redact_space_read_json(content: &str) -> String {
    if let Ok(mut value) = serde_json::from_str::<serde_json::Value>(content) {
        if let Some(obj) = value.as_object_mut() {
            if obj
                .get("result")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|s| s.starts_with("text:"))
            {
                obj.insert(
                    "result".to_owned(),
                    serde_json::Value::String("[omitted]".to_owned()),
                );
                if let Ok(serialized) = serde_json::to_string(&value) {
                    return serialized;
                }
            }
        }
    }
    // Preserve JSON metadata even when wrapped inside spotlight delimiters.
    if let (Some(start), Some(end)) = (content.find('{'), content.rfind('}')) {
        if end > start {
            if let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&content[start..=end])
            {
                if let Some(obj) = value.as_object_mut() {
                    if obj
                        .get("result")
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(|s| s.starts_with("text:"))
                    {
                        obj.insert(
                            "result".to_owned(),
                            serde_json::Value::String("[omitted]".to_owned()),
                        );
                        if let Ok(serialized) = serde_json::to_string(&value) {
                            return format!(
                                "{}{}{}",
                                &content[..start],
                                serialized,
                                &content[end + 1..]
                            );
                        }
                    }
                }
            }
        }
    }
    "Desktop file contents omitted".into()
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
            m.content = redact_space_read_json(&m.content);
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
    let registered_tool = registry.get(&invocation.tool_name);
    let provisional_routine = crate::agent_loops::is_provisional_context(&invocation.context);
    let action = invocation
        .arguments
        .get("action")
        .and_then(serde_json::Value::as_str);
    let publishes_or_delegates = registered_tool
        .as_ref()
        .is_some_and(|t| t.blocks_provisional_routine(&invocation.arguments))
        || match invocation.tool_name.as_str() {
            "message_agent" | "channel_react" | "channel_profile" | "channel_schedule"
            | "send_user" | "render_ui" | "request_user_input" | "subagent" => true,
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
    let in_subagent = invocation
        .context
        .conversation_id
        .as_deref()
        .is_some_and(|id| id.starts_with(crate::engine::subagents::SUBAGENT_CONVERSATION_PREFIX));
    if in_subagent {
        let tool = invocation.tool_name.as_str();
        let allowed_in_ro = registered_tool.as_ref().map_or_else(
            || crate::engine::subagents::READ_ONLY_TOOLS.contains(&tool),
            |t| t.allows_in_read_only_subagent(&invocation.arguments),
        );
        let denied = crate::engine::subagents::DENIED_SUBAGENT_TOOLS.contains(&tool)
            || (invocation.context.subagent_read_only && !allowed_in_ro);
        if denied {
            let message = format!("Tool `{tool}` is unavailable in this subagent context.");
            emit_tool_end(event_tx, invocation, &message, true).await;
            return (
                message,
                true,
                0,
                Some(ToolFailure::new("subagent_tool_denied", true)),
                None,
            );
        }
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

    let tool = match crate::harness::ExecutionRouter::resolve(registry, invocation) {
        Ok(route) => route.tool,
        Err(crate::harness::RouteError::AmbiguousRuntime {
            tool_name,
            available,
        }) => {
            let msg = format!(
                "Multiple connected devices provide `{tool_name}`: {}. Call the `runtime` tool with action=\"select\" to pick which runtime to target.",
                available.join(", ")
            );
            emit_tool_end(event_tx, invocation, &msg, true).await;
            return (
                msg,
                true,
                0,
                Some(ToolFailure::new("invalid_arguments", true)),
                None,
            );
        }
        Err(crate::harness::RouteError::NotFound) => {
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
        }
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
    let exec_result = match tool.metadata().source.execution_target() {
        crate::tool_contract::ExecutionTarget::Cloud => {
            crate::cloud_executor::execute_cloud_tool(
                tool.as_ref(),
                &invocation.context,
                invocation.arguments.clone(),
            )
            .await
        }
        crate::tool_contract::ExecutionTarget::Client { client_id } => {
            crate::cloud_executor::execute_client_tool(
                tool.as_ref(),
                &invocation.context,
                invocation.arguments.clone(),
                &client_id,
            )
            .await
        }
    };
    let (mut output, mut is_error, mut failure) = (
        exec_result.output,
        exec_result.is_error,
        exec_result.failure,
    );
    let duration_ms = start.elapsed().as_millis() as i64;
    let mut presented = None;
    if !is_error && matches!(invocation.tool_name.as_str(), "send_user" | "render_ui") {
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

    if !is_error && !tool.metadata().source.is_client() {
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

#[cfg(test)]
mod subagent_guard_tests {
    use super::*;
    use crate::runtime_context::ToolExecutionContext;

    #[tokio::test]
    async fn subagent_denies_disallowed_and_non_read_only_tools_at_dispatch() {
        let registry = Arc::new(ToolRegistry::new());
        let denied_call = ToolInvocation {
            call_id: "c1".to_owned(),
            tool_name: "send_user".to_owned(),
            arguments: serde_json::json!({}),
            context: ToolExecutionContext {
                conversation_id: Some("subagent:r1".to_owned()),
                subagent_read_only: false,
                ..Default::default()
            },
        };
        let out = execute_invocation(
            denied_call,
            registry.clone(),
            TaintLevel::Clean,
            None,
            None,
            None,
        )
        .await;
        assert!(out.is_error);
        assert_eq!(out.failure_kind.as_deref(), Some("subagent_tool_denied"));

        let ro_call = ToolInvocation {
            call_id: "c2".to_owned(),
            tool_name: "bash".to_owned(),
            arguments: serde_json::json!({ "command": "echo hi" }),
            context: ToolExecutionContext {
                conversation_id: Some("subagent:r2".to_owned()),
                subagent_read_only: true,
                ..Default::default()
            },
        };
        let out_ro =
            execute_invocation(ro_call, registry, TaintLevel::Clean, None, None, None).await;
        assert!(out_ro.is_error);
        assert_eq!(out_ro.failure_kind.as_deref(), Some("subagent_tool_denied"));
    }

    struct MockMultiActionTool;

    #[async_trait::async_trait]
    impl crate::tool_contract::Tool for MockMultiActionTool {
        fn name(&self) -> &str {
            "mock_multi"
        }
        fn description(&self) -> &str {
            "mock multi-action tool"
        }
        fn parameters(&self) -> serde_json::Value {
            serde_json::json!({ "type": "object" })
        }
        fn allows_in_read_only_subagent(&self, args: &serde_json::Value) -> bool {
            args.get("action").and_then(|v| v.as_str()) == Some("read_item")
        }
        fn blocks_provisional_routine(&self, args: &serde_json::Value) -> bool {
            args.get("action").and_then(|v| v.as_str()) == Some("write_item")
        }
        async fn execute_with_context(
            &self,
            _ctx: &crate::tool_contract::ToolContext,
            _args: serde_json::Value,
        ) -> rushdino_common::Result<String> {
            Ok("ok".to_owned())
        }
    }

    #[tokio::test]
    async fn provisional_routine_honors_tool_capability_declaration() {
        let registry = ToolRegistry::new();
        registry.register(MockMultiActionTool);
        let registry = Arc::new(registry);
        let blocked_call = ToolInvocation {
            call_id: "sp-write".to_owned(),
            tool_name: "mock_multi".to_owned(),
            arguments: serde_json::json!({ "action": "write_item" }),
            context: ToolExecutionContext {
                root_chat: Some(crate::runtime_context::RootChat {
                    session_id: None,
                    conversation_id: "routine:test".to_owned(),
                }),
                ..Default::default()
            },
        };
        let out = execute_invocation(
            blocked_call,
            registry.clone(),
            TaintLevel::Clean,
            None,
            None,
            None,
        )
        .await;
        assert!(out.is_error, "write_item must be blocked");
        assert_eq!(out.failure_kind.as_deref(), Some("action_blocked"));

        let allowed_call = ToolInvocation {
            call_id: "sp-read".to_owned(),
            tool_name: "mock_multi".to_owned(),
            arguments: serde_json::json!({ "action": "read_item" }),
            context: ToolExecutionContext {
                root_chat: Some(crate::runtime_context::RootChat {
                    session_id: None,
                    conversation_id: "routine:test".to_owned(),
                }),
                ..Default::default()
            },
        };
        let out =
            execute_invocation(allowed_call, registry, TaintLevel::Clean, None, None, None).await;
        assert!(!out.is_error, "read_item must be allowed");
    }

    #[test]
    fn strip_space_history_replaces_only_text_result_and_preserves_metadata() {
        use rushdino_common::models::{Message, Role, ToolCall};
        let mut messages = vec![
            Message {
                tool_calls: Some(vec![ToolCall {
                    id: "c-read".to_owned(),
                    name: "space".to_owned(),
                    arguments: serde_json::json!({"action": "local_job_status", "operation_id": "op-1"}),
                }]),
                ..Message::new("a1", Role::Assistant, "")
            },
            Message::new(
                "c-read",
                Role::Tool,
                serde_json::json!({
                    "state": "completed",
                    "path": "App.canvas/frame.svg",
                    "modified_at": "2026-12-22T00:00:00Z",
                    "link": "rushdino://space/personal/App.canvas/frame.svg",
                    "result": "text:<svg>secret</svg>"
                })
                .to_string(),
            ),
            Message {
                tool_calls: Some(vec![ToolCall {
                    id: "c-spot".to_owned(),
                    name: "space".to_owned(),
                    arguments: serde_json::json!({"action": "local_job_status", "operation_id": "op-2"}),
                }]),
                ..Message::new("a2", Role::Assistant, "")
            },
            Message::new(
                "c-spot",
                Role::Tool,
                rushdino_security::spotlight::wrap(
                    "space",
                    &serde_json::json!({
                        "state": "completed",
                        "path": "notes.md",
                        "modified_at": "2026-12-22T01:00:00Z",
                        "result": "text:private body"
                    })
                    .to_string(),
                ),
            ),
        ];
        strip_space_history(&mut messages);
        let parsed: serde_json::Value = serde_json::from_str(&messages[1].content).unwrap();
        assert_eq!(parsed["result"], "[omitted]");
        assert_eq!(parsed["modified_at"], "2026-12-22T00:00:00Z");
        assert_eq!(parsed["path"], "App.canvas/frame.svg");
        assert_eq!(
            parsed["link"],
            "rushdino://space/personal/App.canvas/frame.svg"
        );
        assert!(!messages[1].content.contains("<svg>secret</svg>"));
        assert!(messages[3].content.contains("\"result\":\"[omitted]\""));
        assert!(messages[3]
            .content
            .contains("\"modified_at\":\"2026-12-22T01:00:00Z\""));
        assert!(!messages[3].content.contains("private body"));
    }

    #[tokio::test]
    async fn read_only_subagent_honors_tool_capability_declaration() {
        let registry = ToolRegistry::new();
        registry.register(MockMultiActionTool);
        let registry = Arc::new(registry);
        let denied_call = ToolInvocation {
            call_id: "ro-write".to_owned(),
            tool_name: "mock_multi".to_owned(),
            arguments: serde_json::json!({ "action": "write_item" }),
            context: ToolExecutionContext {
                conversation_id: Some("subagent:r-space".to_owned()),
                subagent_read_only: true,
                ..Default::default()
            },
        };
        let out = execute_invocation(
            denied_call,
            registry.clone(),
            TaintLevel::Clean,
            None,
            None,
            None,
        )
        .await;
        assert!(out.is_error, "write_item must be denied in RO subagent");
        assert_eq!(out.failure_kind.as_deref(), Some("subagent_tool_denied"));

        let allowed_call = ToolInvocation {
            call_id: "ro-read".to_owned(),
            tool_name: "mock_multi".to_owned(),
            arguments: serde_json::json!({ "action": "read_item" }),
            context: ToolExecutionContext {
                conversation_id: Some("subagent:r-space".to_owned()),
                subagent_read_only: true,
                ..Default::default()
            },
        };
        let out =
            execute_invocation(allowed_call, registry, TaintLevel::Clean, None, None, None).await;
        assert!(!out.is_error, "read_item must be allowed in RO subagent");
    }

    #[test]
    fn what_is_said_in_a_video_stays_with_the_model() {
        let call = |action: &str| ToolInvocation {
            call_id: "c".to_owned(),
            tool_name: "video".to_owned(),
            arguments: serde_json::json!({ "action": action, "path": "talk.mp4" }),
            context: ToolExecutionContext::default(),
        };
        let said = r#"{"state":"completed","result":"text:our secret"}"#;
        assert!(!observable_result(&call("transcribe"), said).contains("secret"));
        let seen = r#"{"state":"completed","result":"seen","times":[1.0]}"#;
        assert_eq!(observable_result(&call("look"), seen), seen);
    }
}
