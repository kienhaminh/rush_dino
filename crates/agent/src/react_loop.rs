use std::{collections::HashSet, future::Future, path::PathBuf, pin::Pin, sync::Arc};

use uuid::Uuid;

use rushdino_common::{
    models::{Message, Role, ToolCall},
    AppError, Result, RichContent,
};
use rushdino_providers::{
    types::{ChatChunk, ChatRequest, ChatResponse},
    Provider,
};
use tokio::sync::mpsc;

mod model_turn;

use model_turn::{Delivery, ModelTurns};

pub use crate::tool_dispatch::ToolTimingRecord;
use crate::{
    compaction::{compact_messages, needs_compaction},
    engine::AgentConfig,
    react_loop_guard::TurnGuard,
    tool_dispatch::{compute_base_taint, dispatch_tool_calls, DispatchContext, DispatchOutcome},
    tool_registry::{SessionToolContext, ToolRegistry},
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
    messages: Vec<Message>,
    config: &AgentConfig,
    event_tx: Option<mpsc::Sender<StreamingEvent>>,
    trace_id: Option<&str>,
    trace: Option<&std::sync::Arc<crate::tracing::TraceContext>>,
) -> Result<(ChatResponse, Vec<Message>, Vec<ToolTimingRecord>)> {
    let turns = ModelTurns {
        provider: &provider,
        delivery: Delivery::Blocking,
        trace_id,
        trace,
        total_usage: None,
    };
    let tool_events = event_tx.as_ref();
    let (response, messages, timing) = drive(
        &provider,
        registry,
        session_ctx,
        messages,
        config,
        tool_events,
        turns,
    )
    .await?;
    Ok((response, messages, timing))
}

#[allow(clippy::too_many_arguments)]
pub async fn run_react_loop_streaming(
    provider: Arc<Provider>,
    registry: Arc<ToolRegistry>,
    session_ctx: Arc<SessionToolContext>,
    messages: Vec<Message>,
    config: &AgentConfig,
    event_tx: mpsc::Sender<StreamingEvent>,
    trace_id: Option<&str>,
    trace: Option<&std::sync::Arc<crate::tracing::TraceContext>>,
) -> Result<(ChatResponse, Vec<Message>, Vec<ToolTimingRecord>)> {
    let turns = ModelTurns {
        provider: &provider,
        delivery: Delivery::Streaming(&event_tx),
        trace_id,
        trace,
        total_usage: None,
    };
    let tool_events = Some(&event_tx);
    let (response, messages, timing) = drive(
        &provider,
        registry,
        session_ctx,
        messages,
        config,
        tool_events,
        turns,
    )
    .await?;
    Ok((response, messages, timing))
}

async fn drive(
    provider: &Arc<Provider>,
    registry: Arc<ToolRegistry>,
    session_ctx: Arc<SessionToolContext>,
    mut messages: Vec<Message>,
    config: &AgentConfig,
    tool_events: Option<&mpsc::Sender<StreamingEvent>>,
    mut turns: ModelTurns<'_>,
) -> Result<(ChatResponse, Vec<Message>, Vec<ToolTimingRecord>)> {
    let trace = turns.trace;
    let (registry, session_ctx) = session_ctx.for_turn(&registry);
    let registry = Arc::new(registry);
    let session_ctx = Arc::new(session_ctx);
    let mut tool_observer =
        session_ctx.tool_observer(&tool_assessment_task(&messages), provider, config, trace);
    let mut last_presented_content: Option<RichContent> = None;
    let mut last_sent_user_content: Option<RichContent> = None;
    let mut all_timing: Vec<ToolTimingRecord> = Vec::new();
    let mut archived = Vec::new();
    let mut guard = TurnGuard::new(config.repeated_tool_calls);
    let mut reminders = crate::code_checks::VerifyReminders::default();
    let mut verify_note: Option<String> = None;
    let turn_time = crate::runtime_context::current_time_message_for(&messages);

    let context_budget = rushdino_providers::catalog::context_budget(
        config.model_override.as_deref().unwrap_or(provider.model()),
        config.max_context_tokens,
    );

    // A compaction whose summary call failed is not retried this turn.
    let mut compaction_stuck = false;
    let mut first_iteration = 0;
    if let Some(saved) = crate::approval_checkpoint::current().and_then(|s| s.get("react").cloned())
    {
        fn restore<T: serde::de::DeserializeOwned>(
            value: &serde_json::Value,
            key: &str,
        ) -> Result<T> {
            serde_json::from_value(value[key].clone()).map_err(|error| {
                rushdino_common::AppError::Agent(format!(
                    "invalid approval continuation {key}: {error}"
                ))
            })
        }
        messages = restore(&saved, "messages")?;
        archived = restore(&saved, "archived")?;
        guard = restore(&saved, "guard")?;
        reminders = restore(&saved, "reminders")?;
        all_timing = restore(&saved, "timing")?;
        last_presented_content = restore(&saved, "presented")?;
        last_sent_user_content = last_presented_content.clone();
        turns.total_usage = restore(&saved, "usage")?;
        compaction_stuck = restore(&saved, "compaction_stuck")?;
        first_iteration = restore::<usize>(&saved, "iteration")? + 1;
        let calls = restore(&saved, "calls")?;
        let (outcome, changed) = dispatch_recording_changes(
            calls,
            DispatchContext {
                registry: registry.clone(),
                base_taint: compute_base_taint(&messages),
                events: tool_events,
                guard: &mut guard,
                trace,
                observer: tool_observer.as_ref(),
                provider: Some(provider.clone()),
            },
        )
        .await;
        verify_note = reminders.note_for(&changed);
        messages.extend(outcome.messages);
        all_timing.extend(outcome.timing);
        if let Some(rc) = outcome.presented {
            last_sent_user_content = Some(rc.clone());
            last_presented_content = (!outcome.non_presentation_ran_after).then_some(rc);
        } else {
            last_presented_content = None;
        }
        crate::project_checkpoint::flush(&messages).await?;
        crate::engine_workflow_sessions::flush_session_checkpoint(&messages).await?;
        if guard.stalled() {
            first_iteration = config.max_iterations;
        }
    }
    for iteration in first_iteration..config.max_iterations {
        if !compaction_stuck && needs_compaction(&messages, context_budget, &config.compaction) {
            let (compacted, failed) =
                compaction(trace, provider, messages.clone(), context_budget, config).await;
            compaction_stuck = failed;
            let retained: HashSet<&str> = compacted
                .iter()
                .map(|message| message.id.as_str())
                .collect();
            let synthetic: HashSet<usize> = messages
                .iter()
                .enumerate()
                .filter(|(_, message)| crate::compaction::summary_of(message).is_some())
                .flat_map(|(index, _)| [index, index + 1])
                .collect();
            archived.extend(
                messages
                    .into_iter()
                    .enumerate()
                    .filter(|(index, message)| {
                        !synthetic.contains(index)
                            && message.role != Role::System
                            && message.is_ephemeral != Some(true)
                            && !retained.contains(message.id.as_str())
                    })
                    .map(|(_, message)| message),
            );
            messages = compacted;
        }
        crate::managed_commands::set_iteration(iteration);
        let mut request =
            build_chat_request(messages.clone(), &session_ctx, config, &guard, &turn_time);
        if let Some(note) = verify_note.take() {
            request.messages.push(ephemeral_note(note));
        }
        let call = crate::tracing::LlmCall::start(
            &request,
            crate::tracing::purpose::of_iteration(iteration),
        )
        .with_context(&request, trace);
        let response = turns.call(request, &call, &messages).await?;

        if response.tool_calls.is_empty() {
            let presented = last_presented_content.take().or_else(|| {
                response
                    .content
                    .trim()
                    .is_empty()
                    .then(|| last_sent_user_content.take())
                    .flatten()
            });
            let response = turns.conclude(response, presented, &mut messages).await?;
            return Ok((
                response,
                completion_transcript(messages, archived),
                all_timing,
            ));
        }

        messages.push(Message {
            tool_calls: Some(response.tool_calls.clone()),
            thinking: response.thinking.clone(),
            ..Message::new(
                Uuid::new_v4().to_string(),
                Role::Assistant,
                response.content.clone(),
            )
        });
        crate::project_checkpoint::flush(&messages).await?;
        crate::engine_workflow_sessions::flush_session_checkpoint(&messages).await?;

        if let Some(observer) = tool_observer.as_mut() {
            session_ctx.refresh_tool_observer(observer);
        }
        if let Some(mut checkpoint) = crate::approval_checkpoint::current() {
            checkpoint["react"] = serde_json::json!({
                "messages": messages, "archived": archived, "guard": guard,
                "reminders": reminders, "timing": all_timing, "presented": last_presented_content,
                "usage": turns.total_usage, "compaction_stuck": compaction_stuck,
                "iteration": iteration, "calls": response.tool_calls, "completed": {},
            });
            crate::approval_checkpoint::update(checkpoint);
            let _ = crate::approval_checkpoint::flush().await;
        }
        let (outcome, changed) = dispatch_recording_changes(
            response.tool_calls,
            DispatchContext {
                registry: registry.clone(),
                base_taint: compute_base_taint(&messages),
                events: tool_events,
                guard: &mut guard,
                trace,
                observer: tool_observer.as_ref(),
                provider: Some(provider.clone()),
            },
        )
        .await;
        verify_note = reminders.note_for(&changed);
        messages.extend(outcome.messages);
        crate::project_checkpoint::flush(&messages).await?;
        crate::engine_workflow_sessions::flush_session_checkpoint(&messages).await?;
        all_timing.extend(outcome.timing);
        if let Some(rc) = outcome.presented {
            last_sent_user_content = Some(rc.clone());
            last_presented_content = (!outcome.non_presentation_ran_after).then_some(rc);
        } else {
            last_presented_content = None;
        }

        if guard.stalled() {
            break;
        }

        if config.turn_delay_ms > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(config.turn_delay_ms)).await;
        }
    }

    // Max iterations or a loop stall — make one final no-tools call so the model can
    // summarise what it has done and give the user a coherent response.
    // The persisted conversation history means the user can continue with a follow-up.
    if config.max_iterations == 0 {
        return Err(AppError::Agent("empty ReAct execution".to_owned()));
    }
    note_wrap_up_reason(trace, &guard);

    let mut wrap_up_request =
        build_chat_request(messages.clone(), &session_ctx, config, &guard, &turn_time);
    wrap_up_request.tools = None;
    wrap_up_request
        .messages
        .push(wrap_up_notice(guard.stalled(), &all_timing));
    let wrap_up_call =
        crate::tracing::LlmCall::wrap_up(&wrap_up_request).with_context(&wrap_up_request, trace);
    let response = turns
        .call(wrap_up_request, &wrap_up_call, &messages)
        .await?;
    let presented = last_presented_content.take().or_else(|| {
        response
            .content
            .trim()
            .is_empty()
            .then(|| last_sent_user_content.take())
            .flatten()
    });
    let response = turns.conclude(response, presented, &mut messages).await?;
    Ok((
        response,
        completion_transcript(messages, archived),
        all_timing,
    ))
}

// The helpers below build their futures boxed and outside `drive`, whose poll frame
// every delegation level repeats on one stack.

fn dispatch_recording_changes<'a>(
    calls: Vec<ToolCall>,
    ctx: DispatchContext<'a>,
) -> impl Future<Output = (DispatchOutcome, Vec<PathBuf>)> + 'a {
    crate::code_checks::recording_changes(Box::pin(dispatch_tool_calls(calls, ctx)))
}

fn compaction<'a>(
    trace: Option<&'a Arc<crate::tracing::TraceContext>>,
    provider: &'a Arc<Provider>,
    messages: Vec<Message>,
    context_budget: usize,
    config: &'a AgentConfig,
) -> Pin<Box<impl Future<Output = (Vec<Message>, bool)> + 'a>> {
    Box::pin(crate::tracing::scope::within(
        trace,
        compact_messages(provider, messages, context_budget, &config.compaction),
    ))
}

/// Tells the tool-free wrap-up call which file changes this turn actually made,
/// so a turn stopped mid-task cannot report an edit it never ran.
fn wrap_up_notice(stalled: bool, timing: &[ToolTimingRecord]) -> Message {
    let reason = if stalled {
        "A repeated tool call was refused, so tool use stopped, possibly before the task was done."
    } else {
        "The turn reached its tool-call limit, so tool use stopped, possibly before the task was done."
    };
    let changes: Vec<_> = ["write", "edit"]
        .into_iter()
        .filter_map(|tool| {
            let count = timing
                .iter()
                .filter(|record| record.tool_name == tool && !record.is_error)
                .count();
            (count > 0).then(|| {
                let times = if count == 1 { "time" } else { "times" };
                format!("`{tool}` succeeded {count} {times} this turn.")
            })
        })
        .collect();
    let changes = if changes.is_empty() {
        "No `write` or `edit` call succeeded this turn.".to_owned()
    } else {
        changes.join(" ")
    };
    ephemeral_note(format!(
        "[runtime context — ephemeral]\n## Tools stopped\n{reason} {changes} \
         Report only what the tool results above show. Do not say you created, added, \
         changed or saved anything that no successful tool result shows; say plainly \
         what is still undone."
    ))
}

/// Runtime context for one model request: never saved, never sent again.
fn ephemeral_note(content: String) -> Message {
    let mut message = Message::new(Uuid::new_v4().to_string(), Role::User, content);
    message.is_ephemeral = Some(true);
    message
}

// Compacted originals belong in persistence, never in subsequent model requests.
fn completion_transcript(mut messages: Vec<Message>, archived: Vec<Message>) -> Vec<Message> {
    let prefix = messages
        .iter()
        .take_while(|message| message.role == Role::System || message.is_ephemeral == Some(true))
        .count();
    messages.splice(prefix..prefix, archived);
    messages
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

fn build_chat_request(
    messages: Vec<Message>,
    session_ctx: &SessionToolContext,
    config: &AgentConfig,
    guard: &TurnGuard,
    turn_time: &Message,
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
    crate::runtime_context::insert_time_message(&mut req, turn_time.clone());
    let pending = match crate::managed_commands::pending_projection() {
        Ok(pending) if pending.is_empty() => None,
        Ok(pending) => Some(format!(
            "Pending managed commands (reuse their request identity to reconcile; do not start duplicates): {}",
            serde_json::json!(pending)
        )),
        Err(_) => Some(
            "Managed command recovery state is unavailable. Do not repeat managed mutations.".into(),
        ),
    };
    if let Some(pending) = pending {
        let mut message = Message::new("managed-commands-pending", Role::User, pending);
        message.is_ephemeral = Some(true);
        crate::runtime_context::insert_time_message(&mut req, message);
    }
    req
}

#[cfg(test)]
#[path = "react_loop_tests.rs"]
mod tests;
