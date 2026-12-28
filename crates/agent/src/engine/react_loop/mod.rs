use std::{collections::HashSet, future::Future, pin::Pin, sync::Arc};

use uuid::Uuid;

use rushdino_common::{
    models::{Message, Role, ToolCall},
    rich_content::RichContentBlock,
    AppError, Result, RichContent,
};
use rushdino_providers::{
    types::{ChatRequest, ChatResponse, CliSandbox},
    Provider,
};
use tokio::sync::mpsc;

mod model_turn;

use model_turn::forget_sent_reply;
use model_turn::ModelTurns;
pub(crate) use model_turn::{is_final_send, note_send_user, suppress_board_draft, SentReply};

pub use crate::tool_router::ToolTimingRecord;
use crate::{
    compaction::{compact_messages, needs_compaction_with_tools},
    engine::AgentConfig,
    react_loop_guard::TurnGuard,
    runtime_context::ToolExecutionContext,
    tool_registry::{SessionToolContext, ToolRegistry},
    tool_router::{compute_base_taint, dispatch_tool_calls, DispatchContext, DispatchOutcome},
};

// Task updates and other text-only calls can intervene before the model reports
// what it saw. Keep a bounded window through the report, never across turns.
fn retain_comparison_images(history: &mut [Message]) {
    for message in history
        .iter_mut()
        .rev()
        .filter(|m| m.tool_image.is_some())
        .skip(crate::tool_router::MAX_TOOL_IMAGES)
    {
        message.tool_image = None;
    }
}

// Only the next ordinary model call receives a tool clip. Keep the text result,
// comparison images and user-supplied attachments for subsequent requests.
fn clear_tool_audio(messages: &mut [Message]) {
    for message in messages.iter_mut().filter(|m| m.role == Role::Tool) {
        message.attachments.clear();
    }
}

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
    TextDelta {
        text: String,
    },
    ThinkingDelta {
        thinking: String,
    },
    DraftReset,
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
    exec_ctx: &ToolExecutionContext,
    messages: Vec<Message>,
    config: &AgentConfig,
    event_tx: Option<mpsc::Sender<StreamingEvent>>,
    trace_id: Option<&str>,
    trace: Option<&std::sync::Arc<crate::tracing::TraceContext>>,
) -> Result<(ChatResponse, Vec<Message>, Vec<ToolTimingRecord>)> {
    let mut context = exec_ctx.clone();
    if let Some(channel) = crate::channel_turn::channel_of_context(&context) {
        context.action_request = crate::action_origin::operator_channel_request(&context, &channel)
            .await
            .map(Arc::from);
        context.generated_channel_images = Some(Arc::default());
    }
    if let Some(request) = &context.action_request {
        let redactor = trace
            .map(|trace| trace.store.secret_redactor())
            .or_else(|| session_ctx.secret_redactor());
        if context.desktop_turn {
            context.desktop_cli_redactor = redactor.clone();
        }
        if rushdino_security::validation::screen_agent_output(
            request.as_bytes(),
            redactor.as_deref(),
        )
        .is_err()
        {
            context.action_request = None;
        }
    }
    let exec_ctx = &context;
    let tool_events = event_tx.as_ref();
    let turns = ModelTurns {
        provider: &provider,
        exec_ctx,
        trace_id,
        trace,
        total_usage: None,
        event_tx: tool_events,
        sent_reply: SentReply::default(),
    };
    let (response, messages, timing) = drive(
        &provider,
        registry,
        session_ctx,
        exec_ctx,
        messages,
        config,
        tool_events,
        turns,
    )
    .await?;
    Ok((response, messages, timing))
}

/// The error of a run that hit its tool limit and could not answer in its tools-off last step.
const TOOL_LIMIT_REASON: &str = "Agent reached its tool-call limit";

#[allow(clippy::too_many_arguments)]
async fn drive(
    provider: &Arc<Provider>,
    registry: Arc<ToolRegistry>,
    session_ctx: Arc<SessionToolContext>,
    exec_ctx: &ToolExecutionContext,
    mut messages: Vec<Message>,
    config: &AgentConfig,
    tool_events: Option<&mpsc::Sender<StreamingEvent>>,
    mut turns: ModelTurns<'_>,
) -> Result<(ChatResponse, Vec<Message>, Vec<ToolTimingRecord>)> {
    let trace = turns.trace;
    let (registry, session_ctx) = session_ctx.for_turn(&registry);
    let registry = Arc::new(registry);
    let session_ctx = Arc::new(session_ctx.for_audience(exec_ctx).await);
    let mut tool_observer = session_ctx.tool_observer(
        &tool_assessment_task(&messages),
        provider,
        config,
        trace,
        Some(exec_ctx),
    );
    let mut last_sent_user_content: Option<RichContent> = None;
    let mut turn_ui_widgets: Vec<RichContentBlock> = Vec::new();
    let mut all_timing: Vec<ToolTimingRecord> = Vec::new();
    let mut archived = Vec::new();
    let mut guard = TurnGuard::new(config.repeated_tool_calls);

    let context_budget = rushdino_providers::catalog::context_budget_with(
        config.model_override.as_deref().unwrap_or(provider.model()),
        config.max_context_tokens,
        config.context_window_lookup.as_ref(),
    );

    if provider.is_cli_headless() {
        return drive_cli_headless(
            provider,
            registry,
            session_ctx,
            exec_ctx,
            messages,
            config,
            tool_events,
            tool_observer.as_ref(),
            &mut turns,
        )
        .await;
    }

    let tools = session_ctx.turn_tools(exec_ctx, &registry);
    // A compaction whose summary call failed is not retried this turn.
    let mut compaction_stuck = false;
    let mut output_continuations = 0;
    let mut memory_recheck = false;
    let mut link_recheck = false;
    let mut final_step_noted = false;
    let mut board_owns_reply = false;
    let mut iteration = 0;
    // A routine run asks the user at its limit whether to keep going (`run_pause`); keeping
    // going gives it a fresh allowance from there.
    let pauses = crate::engine::run_pause::pauses_at_limit(exec_ctx);
    let mut limit = config.max_iterations;
    while iteration <= limit && !guard.stalled() {
        if inject_steering(exec_ctx, &mut messages, &archived, false).await? {
            last_sent_user_content = None;
            forget_sent_reply(&turns.sent_reply);
        }
        // At the tool limit the bot gets one last step with tools off, to answer from what it
        // has instead of the run ending in an error. A run allowed no tool rounds has nothing
        // to wrap up.
        let mut final_step = iteration == limit && iteration > 0;
        if final_step && pauses && !final_step_noted {
            let check = check_progress(
                &mut turns,
                &messages,
                &tools.definitions(),
                config,
                exec_ctx,
                iteration,
            )
            .await;
            if let Some(trace) = trace {
                trace.set_attribute("pausedAtLimit", serde_json::Value::from(iteration));
            }
            let keep_going = crate::engine::run_pause::ask(exec_ctx, check, iteration).await;
            crate::runtime::check_active_execution(Some(exec_ctx)).await?;
            if keep_going {
                limit = iteration + config.max_iterations;
                final_step = false;
            }
        }
        if final_step && !final_step_noted {
            final_step_noted = true;
            if let Some(trace) = trace {
                trace.set_attribute("maxIterationsReached", serde_json::Value::Bool(true));
            }
            let mut note = Message::new(
                Uuid::new_v4().to_string(),
                Role::User,
                include_str!("../../../../catalog/prompts/recovery/final-step.md"),
            );
            note.is_ephemeral = Some(true);
            messages.push(note);
        }
        if let Some(observer) = tool_observer.as_mut() {
            observer.task = tool_assessment_task(&messages);
        }
        let active_tools = tools.definitions();
        tracing::debug!(
            iteration,
            tools = ?active_tools.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
            "model tool menu"
        );
        if !compaction_stuck
            && needs_compaction_with_tools(
                &messages,
                &active_tools,
                context_budget,
                &config.compaction,
            )
        {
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
                    .map(|(_, mut message)| {
                        message.tool_image = None;
                        message.attachments.clear();
                        message
                    }),
            );
            messages = compacted;
        }
        let mut retry_empty_call = false;
        let mut continuation_messages = Vec::new();
        let mut content = String::new();
        let mut thinking: Option<String> = None;
        let mut response = loop {
            if !continuation_messages.is_empty()
                && inject_steering(exec_ctx, &mut messages, &archived, false).await?
            {
                continuation_messages.clear();
                content.clear();
                thinking = None;
                last_sent_user_content = None;
                forget_sent_reply(&turns.sent_reply);
                if let Some(tx) = tool_events {
                    let _ = tx.send(StreamingEvent::DraftReset).await;
                }
                if let Some(observer) = tool_observer.as_mut() {
                    observer.task = tool_assessment_task(&messages);
                }
            }
            let prepare = rushdino_common::timing::Stage::new("provider", "prepare");
            let mut request = build_chat_request(messages.clone(), &active_tools, config, exec_ctx);
            clear_tool_audio(&mut messages);
            request.tools_off = final_step;
            if !continuation_messages.is_empty() {
                request.messages.extend(continuation_messages.clone());
                mark_rolling_cache_breakpoint(&mut request.messages);
            }
            let call = crate::tracing::LlmCall::start(
                &request,
                crate::tracing::purpose::of_iteration(iteration),
            )
            .with_context(&request, trace);
            prepare.finish();
            let mut response = match turns.call(request, &call).await {
                Ok(response) => response,
                // A provider that refuses the tools-off request ends the run as it did before.
                Err(AppError::ProviderFailed(failure))
                    if final_step
                        && failure.kind == rushdino_common::ProviderErrorKind::Rejected =>
                {
                    tracing::warn!(error = %failure.message, "tools-off final step was refused");
                    return Err(AppError::Agent(TOOL_LIMIT_REASON.to_owned()));
                }
                Err(err) => return Err(err),
            };
            crate::runtime::check_active_execution(Some(exec_ctx)).await?;
            // A provider may discard malformed arguments but still signal a tool turn.
            // Nothing in this batch was dispatched. Never infer a call from free text.
            if matches!(response.finish_reason.as_str(), "tool_calls" | "tool_use")
                && response.tool_calls.is_empty()
                && response.content.trim().is_empty()
            {
                if retry_empty_call {
                    return Err(AppError::Agent(
                        "Provider signaled a tool call twice without a usable call or reply".into(),
                    ));
                }
                retry_empty_call = true;
                let mut reminder = Message::new(
                    Uuid::new_v4().to_string(),
                    Role::User,
                    include_str!("../../../../catalog/prompts/recovery/empty-call.md"),
                );
                reminder.is_ephemeral = Some(true);
                continuation_messages.push(reminder);
                continue;
            }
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
                include_str!("../../../../catalog/prompts/recovery/continue.md"),
            );
            instruction.is_ephemeral = Some(true);
            continuation_messages.push(instruction);
        };

        if response.tool_calls.is_empty() {
            // Give a skipped write one chance to run. Do not replay an attempted
            // mutation, turn a quote into a request, or persist the draft claim.
            if !memory_recheck
                && iteration < limit
                && crate::action_review::needs_memory_recheck(exec_ctx, &response.content)
                && active_tools.iter().any(|tool| tool.name == "memory")
            {
                memory_recheck = true;
                let mut reminder = Message::new(
                    Uuid::new_v4().to_string(),
                    Role::User,
                    include_str!("../../../../catalog/prompts/recovery/memory.md"),
                );
                reminder.is_ephemeral = Some(true);
                messages.push(reminder);
                if let Some(tx) = tool_events {
                    let _ = tx.send(StreamingEvent::DraftReset).await;
                }
                continue;
            }
            if !response.content.is_empty() {
                let runtime_home = rushdino_common::init::default_home_dir();
                let user_home = crate::safety::link_check::env_user_home();
                response.content = crate::safety::link_check::normalize_links(
                    &response.content,
                    Some(&runtime_home),
                    user_home.as_deref(),
                );
                if !link_recheck && iteration < limit {
                    let check_local_disk = exec_ctx.active_runtime().is_none();
                    let broken = crate::safety::link_check::check_links(
                        &response.content,
                        exec_ctx.run_pool.as_deref(),
                        Some(&runtime_home),
                        check_local_disk,
                    )
                    .await;
                    if !broken.is_empty() {
                        link_recheck = true;
                        let mut reminder = Message::new(
                            Uuid::new_v4().to_string(),
                            Role::User,
                            crate::safety::link_check::recheck_prompt(&broken),
                        );
                        reminder.is_ephemeral = Some(true);
                        messages.push(reminder);
                        if let Some(tx) = tool_events {
                            let _ = tx.send(StreamingEvent::DraftReset).await;
                        }
                        continue;
                    }
                }
            }
            if inject_steering(exec_ctx, &mut messages, &archived, true).await? {
                last_sent_user_content = None;
                forget_sent_reply(&turns.sent_reply);
                if let Some(tx) = tool_events {
                    let _ = tx.send(StreamingEvent::DraftReset).await;
                }
                continue;
            }
            let response = turns
                .conclude(
                    response,
                    last_sent_user_content.take(),
                    std::mem::take(&mut turn_ui_widgets),
                    &mut messages,
                )
                .await?;
            return Ok((
                response,
                completion_transcript(messages, archived),
                all_timing,
            ));
        }

        // Tool calls past the limit never run, including any from the tools-off last step.
        if iteration == limit {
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
                exec_ctx,
                history: &messages,
            },
        )
        .await;
        messages.extend(outcome.messages);
        retain_comparison_images(&mut messages);
        if let Some(rc) = outcome.presented {
            last_sent_user_content = Some(rc);
        }
        turn_ui_widgets.extend(outcome.ui_widgets);
        let mut final_sent = false;
        for record in &outcome.timing {
            if record.tool_name == "tasks"
                && !record.is_error
                && matches!(
                    record.arguments["action"].as_str(),
                    Some("ask" | "pause" | "wait_until" | "wait_for")
                )
            {
                final_sent = true;
            }
            if record.tool_name == "send_user" && !record.is_error {
                note_send_user(&turns.sent_reply, &record.arguments);
                final_sent |= is_final_send(&record.arguments);
            }
        }
        if !board_owns_reply
            && outcome
                .timing
                .iter()
                .any(|r| r.tool_name == "tasks" && !r.is_error && r.arguments["action"] == "create")
        {
            if let (Some(pool), Some(run)) = (&exec_ctx.run_pool, &exec_ctx.run_id) {
                board_owns_reply = crate::tasks::TaskStore::new(pool.clone())
                    .has_task_reply(run)
                    .await?;
                if board_owns_reply {
                    // Keep accepting sibling assignments, but never stream a competing draft.
                    turns.event_tx = None;
                    if let Some(tx) = tool_events {
                        let _ = tx.send(StreamingEvent::DraftReset).await;
                    }
                }
            }
        }
        all_timing.extend(outcome.timing);

        // A final answer or a committed wait ends the run without another model call.
        if final_sent {
            let closing = ChatResponse {
                content: String::new(),
                tool_calls: Vec::new(),
                rich_content: None,
                usage: None,
                finish_reason: "stop".to_owned(),
                total_ms: response.total_ms,
                ttft_ms: response.ttft_ms,
                thinking: None,
                anthropic_content: None,
            };
            let response = turns
                .conclude(
                    closing,
                    last_sent_user_content.take(),
                    std::mem::take(&mut turn_ui_widgets),
                    &mut messages,
                )
                .await?;
            return Ok((
                response,
                completion_transcript(messages, archived),
                all_timing,
            ));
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
        ("maxIterationsReached", TOOL_LIMIT_REASON)
    };
    if let Some(trace) = trace {
        trace.set_attribute(attribute, serde_json::Value::Bool(true));
    }
    Err(AppError::Agent(reason.to_owned()))
}

/// One stateless CLI call per round. On Main's own turn the user's messages sent meanwhile
/// reach the CLI in RushDino tool results; any still unseen when it answers start one more
/// round, whose prompt holds the unshown answer and those messages.
#[allow(clippy::too_many_arguments)]
async fn drive_cli_headless(
    provider: &Arc<Provider>,
    registry: Arc<ToolRegistry>,
    session_ctx: Arc<SessionToolContext>,
    exec_ctx: &ToolExecutionContext,
    mut messages: Vec<Message>,
    config: &AgentConfig,
    tool_events: Option<&mpsc::Sender<StreamingEvent>>,
    tool_observer: Option<&crate::tool_call_metrics::ToolCallObserver>,
    turns: &mut ModelTurns<'_>,
) -> Result<(ChatResponse, Vec<Message>, Vec<ToolTimingRecord>)> {
    let active_tools =
        crate::tool_search::without_search(session_ctx.offered_definitions(exec_ctx));
    let mut all_timing = Vec::new();
    let mut ui_widgets = Vec::new();
    let mut round = 0;
    loop {
        let prepare = rushdino_common::timing::Stage::new("provider", "prepare");
        let mut request = build_chat_request(messages.clone(), &active_tools, config, exec_ctx);
        let allowed_tools = request.tools.take().unwrap_or_default();
        let bridge = if allowed_tools.is_empty() {
            None
        } else {
            Some(
                crate::mcp_bridge::McpToolBridge::start(
                    registry.clone(),
                    exec_ctx.clone(),
                    compute_base_taint(&messages),
                    tool_events.cloned(),
                    turns.trace.cloned(),
                    tool_observer.cloned(),
                    provider.clone(),
                    allowed_tools,
                    Arc::clone(&turns.sent_reply),
                    messages.iter().map(|message| message.id.clone()).collect(),
                )
                .await?,
            )
        };
        request.cli_sandbox = cli_sandbox(exec_ctx, bridge.is_some());
        if let Some(bridge) = &bridge {
            request.mcp_bridge = Some(bridge.endpoint());
            if crate::steering::steerable(exec_ctx).is_some() {
                request.messages.push(Message::new(
                    Uuid::new_v4().to_string(),
                    Role::System,
                    include_str!("../../../../catalog/prompts/recovery/steering-cli.md"),
                ));
            }
        }
        let call =
            crate::tracing::LlmCall::start(&request, crate::tracing::purpose::of_iteration(round))
                .with_context(&request, turns.trace);
        prepare.finish();

        let call_result = turns.call(request, &call).await;
        let outcome = match bridge {
            Some(bridge) => bridge.close().await,
            None => Default::default(),
        };
        all_timing.extend(outcome.timing);
        ui_widgets.extend(outcome.ui_widgets);
        // Handed over in tool results: the CLI's answer already saw them.
        messages.extend(outcome.steering);
        let response = call_result?;
        crate::runtime::check_active_execution(Some(exec_ctx)).await?;

        let seen = messages.iter().map(|message| message.id.as_str()).collect();
        let mut pending = crate::steering::take(exec_ctx, &seen, true).await?;
        let deltas = crate::steering::take_teammate_deltas(exec_ctx).await?;
        pending.extend(deltas);
        if pending.is_empty() {
            let response = turns
                .conclude(response, outcome.presented, ui_widgets, &mut messages)
                .await?;
            let messages = completion_transcript(messages, Vec::new());
            return Ok((response, messages, all_timing));
        }
        // As in the native loop, the answer written before these messages is not shown.
        forget_sent_reply(&turns.sent_reply);
        if let Some(tx) = tool_events {
            let _ = tx.send(StreamingEvent::DraftReset).await;
        }
        let mut unshown = Message::new(
            Uuid::new_v4().to_string(),
            Role::Assistant,
            response.content,
        );
        unshown.is_ephemeral = Some(true);
        messages.push(unshown);
        messages.extend(pending);
        let mut note = Message::new(
            Uuid::new_v4().to_string(),
            Role::User,
            include_str!("../../../../catalog/prompts/recovery/steering-follow-up.md"),
        );
        note.is_ephemeral = Some(true);
        messages.push(note);
        round += 1;
    }
}

/// Keep scoped turns isolated from provider plugins even without a tool bridge.
fn cli_sandbox(exec_ctx: &ToolExecutionContext, bridge: bool) -> CliSandbox {
    // Tasks run in isolated conversations. Their IDs do not identify the
    // originating channel, and provider plugins must not bypass the task grant.
    if exec_ctx.read_only
        || exec_ctx.is_task()
        || crate::channel_turn::channel_of_context(exec_ctx).is_some()
        || exec_ctx.telegram_card_dm_id.is_some()
        || matches!(
            exec_ctx.space_binding,
            crate::space_binding::SpaceBinding::DesktopSpace { .. }
        )
    {
        return CliSandbox::ChannelRestricted;
    }
    if !bridge {
        return CliSandbox::Scratch;
    }
    match &exec_ctx.workspace_override {
        Some(root) if exec_ctx.turn != crate::caller::TurnAuthority::Background => {
            CliSandbox::Workspace { root: root.clone() }
        }
        _ => CliSandbox::Scratch,
    }
}

async fn inject_steering(
    context: &ToolExecutionContext,
    messages: &mut Vec<Message>,
    archived: &[Message],
    close: bool,
) -> Result<bool> {
    let seen = messages
        .iter()
        .chain(archived)
        .map(|message| message.id.as_str())
        .collect();
    let mut pending = crate::steering::take(context, &seen, close).await?;
    let deltas = crate::steering::take_teammate_deltas(context).await?;
    pending.extend(deltas);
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
    crate::tool_orchestrator::strip_space_history(&mut messages);
    for message in &mut messages {
        message.tool_image = None;
        message.attachments.clear();
    }
    messages
}

fn mark_rolling_cache_breakpoint(messages: &mut [Message]) {
    if let Some(last) = messages
        .iter_mut()
        .rev()
        .find(|m| m.role != Role::System && m.is_ephemeral != Some(true))
    {
        last.cache_breakpoint = Some(true);
    }
}

/// How a run at its step limit is going, as its model judges its own steps with tools off. The
/// check is not kept in the transcript; when it fails, the fallback says how many steps it took.
async fn check_progress(
    turns: &mut ModelTurns<'_>,
    messages: &[Message],
    defs: &[rushdino_providers::types::ToolDefinition],
    config: &AgentConfig,
    exec_ctx: &ToolExecutionContext,
    iteration: usize,
) -> crate::engine::run_pause::PauseCheck {
    let mut check = messages.to_vec();
    clear_tool_audio(&mut check);
    let mut note = Message::new(
        Uuid::new_v4().to_string(),
        Role::User,
        crate::engine::run_pause::CHECK_PROMPT,
    );
    note.is_ephemeral = Some(true);
    check.push(note);
    let mut request = build_chat_request(check, defs, config, exec_ctx);
    request.tools_off = true;
    let call =
        crate::tracing::LlmCall::start(&request, crate::tracing::purpose::of_iteration(iteration))
            .with_context(&request, turns.trace);
    // The check is for the card, never streamed to a chat.
    let events = turns.event_tx.take();
    let response = turns.call(request, &call).await;
    turns.event_tx = events;
    match response {
        Ok(response) => crate::engine::run_pause::parse_check(&response.content),
        Err(error) => {
            tracing::warn!(%error, "the progress check of a paused run failed");
            None
        }
    }
    .unwrap_or_else(|| crate::engine::run_pause::fallback_check(iteration))
}

fn build_chat_request(
    mut messages: Vec<Message>,
    defs: &[rushdino_providers::types::ToolDefinition],
    config: &AgentConfig,
    exec_ctx: &ToolExecutionContext,
) -> ChatRequest {
    let tools = (!defs.is_empty()).then(|| defs.to_vec());
    mark_rolling_cache_breakpoint(&mut messages);
    let model = config
        .model_override
        .as_deref()
        .or_else(|| {
            exec_ctx
                .turn_provider
                .as_deref()
                .map(|provider| provider.model())
        })
        .unwrap_or_default();
    let mut req = ChatRequest {
        messages,
        tools,
        temperature: Some(0.2),
        max_tokens: Some(rushdino_providers::catalog::turn_output_tokens(model)),
        model: config.model_override.clone(),
        thinking_level: Some(config.thinking_level.clone()),
        prompt_cache_key: None,
        system_layers: None,
        mcp_bridge: None,
        cli_sandbox: Default::default(),
        tools_off: false,
    };
    crate::prompt_cache::prepare_chat_request(&mut req, Some(exec_ctx));
    req
}

#[cfg(test)]
#[path = "react_loop_tests.rs"]
mod tests;
