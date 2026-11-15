use std::{collections::HashSet, future::Future, pin::Pin, sync::Arc};

use uuid::Uuid;

use rushdino_common::{
    models::{Message, Role, ToolCall},
    AppError, Result, RichContent,
};
use rushdino_providers::{
    types::{ChatRequest, ChatResponse},
    Provider,
};
use tokio::sync::mpsc;

mod model_turn;

use model_turn::ModelTurns;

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
    let mut last_sent_user_content: Option<RichContent> = None;
    let mut all_timing: Vec<ToolTimingRecord> = Vec::new();
    let mut archived = Vec::new();
    let mut guard = TurnGuard::new(config.repeated_tool_calls);
    let turn_time = crate::runtime_context::current_time_message_for(&messages);

    let context_budget = rushdino_providers::catalog::context_budget(
        config.model_override.as_deref().unwrap_or(provider.model()),
        config.max_context_tokens,
    );

    // A compaction whose summary call failed is not retried this turn.
    let mut compaction_stuck = false;
    let mut output_continuations = crate::approval_checkpoint::current()
        .and_then(|saved| saved.get("output_continuations").cloned())
        .map(serde_json::from_value::<usize>)
        .transpose()
        .map_err(|error| AppError::Agent(format!("invalid output continuation budget: {error}")))?
        .unwrap_or(0);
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
        all_timing = restore(&saved, "timing")?;
        last_sent_user_content = restore(&saved, "presented")?;
        turns.total_usage = restore(&saved, "usage")?;
        compaction_stuck = restore(&saved, "compaction_stuck")?;
        first_iteration = restore::<usize>(&saved, "iteration")? + 1;
        let calls = restore(&saved, "calls")?;
        let outcome = dispatch(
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
        messages.extend(outcome.messages);
        all_timing.extend(outcome.timing);
        if let Some(rc) = outcome.presented {
            last_sent_user_content = Some(rc);
        }
        if guard.stalled() {
            first_iteration = config.max_iterations;
        }
    }
    let mut iteration = first_iteration;
    while iteration <= config.max_iterations && !guard.stalled() {
        if inject_steering(&mut messages, &archived, false).await? {
            last_sent_user_content = None;
        }
        if let Some(observer) = tool_observer.as_mut() {
            observer.task = tool_assessment_task(&messages);
        }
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
        let mut continuation_messages = Vec::new();
        let mut content = String::new();
        let mut thinking: Option<String> = None;
        let response = loop {
            if !continuation_messages.is_empty()
                && inject_steering(&mut messages, &archived, false).await?
            {
                continuation_messages.clear();
                content.clear();
                thinking = None;
                last_sent_user_content = None;
                if let Some(observer) = tool_observer.as_mut() {
                    observer.task = tool_assessment_task(&messages);
                }
            }
            let prepare = rushdino_common::timing::Stage::new("provider", "prepare");
            let mut request =
                build_chat_request(messages.clone(), &session_ctx, config, &guard, &turn_time);
            request.messages.extend(continuation_messages.clone());
            let call = crate::tracing::LlmCall::start(
                &request,
                crate::tracing::purpose::of_iteration(iteration),
            )
            .with_context(&request, trace);
            prepare.finish();
            let mut response = turns.call(request, &call).await?;
            crate::runtime::check_active_execution().await?;
            let limited = matches!(response.finish_reason.as_str(), "length" | "max_tokens");
            if !limited && continuation_messages.is_empty() {
                break response;
            }
            let prior_content = content.clone();
            content.push_str(&response.content);
            if let Some(delta) = response.thinking.take() {
                thinking.get_or_insert_default().push_str(&delta);
            }
            if !limited {
                if response.tool_calls.iter().any(|call| {
                    all_timing.iter().any(|done| {
                        done.tool_name == call.name
                            && (done.arguments == call.arguments
                                || (call.name == "send_user"
                                    && done.arguments["text"].as_str().map(str::trim)
                                        == call.arguments["text"].as_str().map(str::trim)))
                    })
                }) {
                    return Err(AppError::Agent(
                        "Answer incomplete: output-limit continuation attempted to repeat an earlier tool call".into(),
                    ));
                }
                if !prior_content.is_empty() {
                    if let Some(blocks) = response.anthropic_content.as_mut() {
                        let at = blocks
                            .iter()
                            .position(|block| {
                                !matches!(
                                    block["type"].as_str(),
                                    Some("thinking" | "redacted_thinking")
                                )
                            })
                            .unwrap_or(blocks.len());
                        blocks.insert(at, serde_json::json!({"type":"text", "text":prior_content}));
                    }
                }
                response.content = content;
                response.thinking = thinking;
                break response;
            }
            if output_continuations >= 2 {
                return Err(AppError::Agent(
                    "Answer incomplete: provider output limit reached after 2 continuations".into(),
                ));
            }
            output_continuations += 1;
            if let Some(mut checkpoint) = crate::approval_checkpoint::current() {
                checkpoint["output_continuations"] = output_continuations.into();
                crate::approval_checkpoint::update(checkpoint);
                crate::approval_checkpoint::flush().await?;
            }
            if let Some(trace) = trace {
                trace.set_attribute("outputLimitContinuations", output_continuations.into());
            }
            // Never dispatch or splice arguments from an interrupted tool batch.
            if !response.content.is_empty() {
                continuation_messages.push(Message::new(
                    Uuid::new_v4().to_string(),
                    Role::Assistant,
                    response.content,
                ));
            }
            let mut instruction = Message::new(
                Uuid::new_v4().to_string(),
                Role::User,
                "[runtime context — ephemeral] The previous response reached its output limit. \
                 Continue from the exact text boundary without repeating earlier text or messages \
                 already sent through send_user. No tools from the interrupted response executed; \
                 regenerate any needed calls in full. Earlier completed tools and their results \
                 remain valid; do not repeat those calls.",
            );
            instruction.is_ephemeral = Some(true);
            continuation_messages.push(instruction);
        };
        crate::runtime::check_active_execution().await?;

        if response.tool_calls.is_empty() {
            if inject_steering(&mut messages, &archived, true).await? {
                last_sent_user_content = None;
                continue;
            }
            let response = turns
                .conclude(response, last_sent_user_content.take(), &mut messages)
                .await?;
            return Ok((
                response,
                completion_transcript(messages, archived),
                all_timing,
            ));
        }

        // The last tool round still needs a response, but cannot authorize more tools.
        if iteration == config.max_iterations {
            break;
        }

        messages.push(Message {
            tool_calls: Some(response.tool_calls.clone()),
            thinking: response.thinking.clone(),
            anthropic_content: response.anthropic_content.clone(),
            ..Message::new(
                Uuid::new_v4().to_string(),
                Role::Assistant,
                response.content.clone(),
            )
        });

        if let Some(observer) = tool_observer.as_mut() {
            session_ctx.refresh_tool_observer(observer);
        }
        if let Some(mut checkpoint) = crate::approval_checkpoint::current() {
            checkpoint["react"] = serde_json::json!({
                "messages": messages, "archived": archived, "guard": guard,
                "timing": all_timing, "presented": last_sent_user_content,
                "usage": turns.total_usage, "compaction_stuck": compaction_stuck,
                "iteration": iteration, "calls": response.tool_calls, "completed": {},
            });
            crate::approval_checkpoint::update(checkpoint);
            let _ = crate::approval_checkpoint::flush().await;
        }
        let outcome = dispatch(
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
        messages.extend(outcome.messages);
        all_timing.extend(outcome.timing);
        if let Some(rc) = outcome.presented {
            last_sent_user_content = Some(rc);
        }

        iteration += 1;
        if guard.stalled() {
            break;
        }

        if config.turn_delay_ms > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(config.turn_delay_ms)).await;
        }
    }

    let (attribute, reason) = if guard.stalled() {
        ("loopStall", "Agent stopped after repeated tool calls")
    } else {
        ("maxIterationsReached", "Agent reached its tool-call limit")
    };
    if let Some(trace) = trace {
        trace.set_attribute(attribute, serde_json::Value::Bool(true));
    }
    Err(AppError::Agent(reason.to_owned()))
}

async fn inject_steering(
    messages: &mut Vec<Message>,
    archived: &[Message],
    close: bool,
) -> Result<bool> {
    let Some(context) = crate::tools::bash::current_tool_execution_context()
        .filter(|context| context.actor_id == "main" && context.delegation_depth == 0)
    else {
        return Ok(false);
    };
    let (Some(run), Some(pool)) = (context.run_id, crate::approval_checkpoint::bound_pool()) else {
        return Ok(false);
    };
    let seen = messages
        .iter()
        .chain(archived)
        .map(|message| message.id.as_str())
        .collect();
    let pending = crate::steering::boundary(&pool, &run, &seen, close).await?;
    let changed = !pending.is_empty();
    messages.extend(pending);
    Ok(changed)
}

// The helpers below build their futures boxed and outside `drive`, whose poll frame
// every delegation level repeats on one stack.

fn dispatch<'a>(
    calls: Vec<ToolCall>,
    ctx: DispatchContext<'a>,
) -> Pin<Box<impl Future<Output = DispatchOutcome> + 'a>> {
    Box::pin(dispatch_tool_calls(calls, ctx))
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

// Compacted originals belong in persistence, never in subsequent model requests.
fn completion_transcript(mut messages: Vec<Message>, archived: Vec<Message>) -> Vec<Message> {
    let prefix = messages
        .iter()
        .take_while(|message| message.role == Role::System || message.is_ephemeral == Some(true))
        .count();
    messages.splice(prefix..prefix, archived);
    messages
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
