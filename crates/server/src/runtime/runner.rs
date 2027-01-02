//! Unified turn runner for all bots (default `main` and every custom bot alike).
//! Every run, session, message, memory write, and live event carries an explicit `bot_id`.
use std::sync::Arc;

use rushdino_agent::{
    bootstrap,
    constants::MEMORY_PROMPT_RULE_LIMIT,
    guard::ToolGuard,
    memory::format_memory_block,
    plugin::PluginContext,
    react_loop::{LoopConfig, LoopEvent, LoopOutcome, ToolExecutor},
    sandbox::{TurnSandbox, TurnSandboxRequest},
    session::{CompactionConfig, ContextSnapshot, Session},
    steering::{TriageDecision, triage_message},
    tool_registry::ToolRegistry,
    tools::{
        BasicToolsConfig, PluginTool, SkillsTool, StatusCallback, TaskTool, TeamTool,
        basic_registry,
    },
    trace::TraceScope,
};
use rushdino_common::{
    AppError, Result,
    models::{Message, Role},
};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::{
    bus::{LiveDelta, RunBus, RunSnapshot, SteeredTarget},
    team::TeamBridge,
};
use crate::{
    constants::{CACHE_IDLE_COMPACT_MIN_TOKENS, STEERING_TRIAGE_DELAY},
    state::{AppState, ResolvedTurn},
};

/// Result returned by [`start_or_steer`] indicating whether a new run started or an active run was steered.
pub(crate) struct RunResponse {
    pub snapshot: RunSnapshot,
    pub steered: bool,
}

/// Per-turn execution context for direct user conversations.
#[derive(Debug, Clone)]
pub struct TurnContext {
    pub final_session_status: &'static str,
    pub allow_bootstrap: bool,
    pub cancel: Option<CancellationToken>,
}

impl TurnContext {
    pub fn direct_chat(_bot_id: &str) -> Self {
        Self {
            final_session_status: "idle",
            allow_bootstrap: true,
            cancel: None,
        }
    }
}

/// Starts a new bot turn or steers `message` into the conversation's active run without losing
/// messages across the run's closing barrier.
pub(crate) async fn start_or_steer(
    state: AppState,
    bot_id: String,
    conversation_id: String,
    message: String,
) -> Result<RunResponse> {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return Err(AppError::Validation("message must not be empty".into()));
    }

    if state.bus.active_run_for(&conversation_id).is_some() {
        let user_msg = Message::new(Uuid::new_v4().to_string(), Role::User, trimmed);
        state
            .store
            .append_for_bot(&conversation_id, &bot_id, std::slice::from_ref(&user_msg))
            .await?;
        state.bus.emit_changed(&conversation_id);

        match state.bus.try_steer(&conversation_id, user_msg) {
            Some(target) => {
                let snapshot = target.snapshot.clone();
                spawn_triage_watcher(state, bot_id, conversation_id, trimmed.to_owned(), target);
                return Ok(RunResponse {
                    snapshot,
                    steered: true,
                });
            }
            None => {
                // Active run just sealed its closing barrier: wait briefly for it to release the
                // slot, then start a new turn reusing the already-persisted user message.
                state.bus.wait_idle(&conversation_id).await;
                let ctx = TurnContext::direct_chat(&bot_id);
                let (snapshot, _) =
                    spawn_turn(state, bot_id, conversation_id, None, ctx, false).await?;
                return Ok(RunResponse {
                    snapshot,
                    steered: false,
                });
            }
        }
    }

    let ctx = TurnContext::direct_chat(&bot_id);
    let (snapshot, _) = spawn_turn(
        state,
        bot_id,
        conversation_id,
        Some(trimmed.to_owned()),
        ctx,
        false,
    )
    .await?;
    Ok(RunResponse {
        snapshot,
        steered: false,
    })
}

/// Steers `message` into one specific active `run_id`, returning `Conflict` if it already ended.
pub(crate) async fn steer_run(
    state: AppState,
    run_id: String,
    message: String,
) -> Result<RunResponse> {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return Err(AppError::Validation("message must not be empty".into()));
    }
    let snap = state
        .bus
        .get_run(&run_id)
        .ok_or_else(|| AppError::NotFound(format!("run '{run_id}' not found")))?;
    let conversation_id = snap
        .conversation_id
        .clone()
        .ok_or_else(|| AppError::Conflict("run has no steerable conversation".into()))?;
    let bot_id = snap.bot_id.clone();

    let user_msg = Message::new(Uuid::new_v4().to_string(), Role::User, trimmed);
    let target = state
        .bus
        .try_steer_run(&run_id, user_msg.clone())
        .ok_or_else(|| AppError::Conflict(format!("run '{run_id}' is no longer steerable")))?;
    state
        .store
        .append_for_bot(&conversation_id, &bot_id, std::slice::from_ref(&user_msg))
        .await?;
    state.bus.emit_changed(&conversation_id);

    let snapshot = target.snapshot.clone();
    spawn_triage_watcher(state, bot_id, conversation_id, trimmed.to_owned(), target);
    Ok(RunResponse {
        snapshot,
        steered: true,
    })
}

/// Starts one bot turn asynchronously and returns its initial `"running"` snapshot after
/// persisting the user message.
pub async fn start_turn(
    state: AppState,
    bot_id: String,
    conversation_id: String,
    message: String,
) -> Result<RunSnapshot> {
    let ctx = TurnContext::direct_chat(&bot_id);
    let (snapshot, _) =
        spawn_turn(state, bot_id, conversation_id, Some(message), ctx, false).await?;
    Ok(snapshot)
}

/// Spawns a lightweight, tool-free background LLM greeting for a newly created custom bot using
/// its `instructions` and shared long-term memory, persisting only the assistant reply.
pub fn start_greeting(state: AppState, bot: crate::store::BotRecord, conversation_id: String) {
    let Ok(resolved) = state.providers.resolve_for_bot(
        bot.profile_id.as_deref(),
        bot.model.as_deref(),
        bot.effort.as_deref(),
    ) else {
        return;
    };

    tokio::spawn(async move {
        if !matches!(state.store.latest_seq(&conversation_id).await, Ok(None)) {
            return;
        }
        let run_id = Uuid::new_v4().to_string();
        let Ok((_, cancel)) = state.bus.begin_run(
            run_id.clone(),
            bot.id.clone(),
            conversation_id.clone(),
            resolved.provider_label.clone(),
            resolved.model_name.clone(),
        ) else {
            return;
        };

        let _ = state.store.set_status(&conversation_id, "running").await;
        state.bus.emit_changed(&conversation_id);

        let result = async {
            let identity = bot.as_identity();
            let rules = state
                .memory
                .list_rules_for_bot(&bot.id, MEMORY_PROMPT_RULE_LIMIT)
                .await?;
            let mut session = Session::open(&conversation_id, &identity, state.store.clone())
                .await?
                .with_bot_id(&bot.id)
                .with_memory_context(format_memory_block(&rules))
                .with_bootstrap_context(Some(bootstrap::greeting_context()));

            let (ev_tx, ev_rx) = mpsc::channel::<LoopEvent>(32);
            let forwarder = tokio::spawn(forward_loop_events(
                Arc::clone(&state.bus),
                run_id.clone(),
                conversation_id.clone(),
                ev_rx,
            ));

            let trace = TraceScope::start(
                state.traces.clone(),
                "greeting",
                &bot.id,
                Some(&conversation_id),
                None,
            )
            .await
            .ok();
            let traced_model = trace.as_ref().map(|t| {
                t.wrap_model(
                    Arc::clone(&resolved.client),
                    resolved.provider_label.clone(),
                    resolved.model_name.clone(),
                )
            });
            let model_ref: &dyn rushdino_agent::react_loop::ModelClient = match &traced_model {
                Some(m) => m,
                None => resolved.client.as_ref(),
            };
            let loop_cfg = LoopConfig {
                max_steps: 1,
                model: resolved.model_name.clone(),
                thinking_level: resolved.thinking_level.clone(),
                compact_threshold: None,
                ..LoopConfig::default()
            };
            let registry = ToolRegistry::new();
            let outcome = session
                .respond(model_ref, &registry, &loop_cfg, Some(&cancel), Some(&ev_tx))
                .await;
            drop(ev_tx);
            let _ = forwarder.await;
            if let Some(t) = trace {
                match &outcome {
                    Ok(out) => t.finish_ok(Some(&out.response.content)).await,
                    Err(err) => t.finish_err(&err.to_string(), Some("greeting_error")).await,
                }
            }
            outcome
        }
        .await;

        let _ = state.store.set_status(&conversation_id, "idle").await;
        match result {
            Ok(_) => state.bus.finish_run(&run_id, "completed", None),
            Err(err) => {
                tracing::warn!(
                    %run_id,
                    bot_id = %bot.id,
                    session_id = %conversation_id,
                    error = %err,
                    "custom bot greeting failed"
                );
                state
                    .bus
                    .finish_run(&run_id, "failed", Some(err.to_string()));
            }
        }
    });
}

/// Runs one bot turn and awaits its completion (used by `POST /api/chat`).
pub async fn run_turn(
    state: AppState,
    bot_id: String,
    conversation_id: String,
    message: String,
) -> Result<(RunSnapshot, LoopOutcome)> {
    let ctx = TurnContext::direct_chat(&bot_id);
    run_turn_with(state, bot_id, conversation_id, message, ctx).await
}

/// Runs one bot turn synchronously with explicit delegation/relay context.
pub async fn run_turn_with(
    state: AppState,
    bot_id: String,
    conversation_id: String,
    message: String,
    ctx: TurnContext,
) -> Result<(RunSnapshot, LoopOutcome)> {
    let (snapshot, rx) = spawn_turn(
        state.clone(),
        bot_id,
        conversation_id,
        Some(message),
        ctx,
        true,
    )
    .await?;
    let outcome = rx
        .expect("sync runner always returns receiver")
        .await
        .map_err(|_| AppError::Agent("bot turn task dropped before finishing".into()))??;
    let final_snap = state.bus.get_run(&snapshot.id).unwrap_or(snapshot);
    Ok((final_snap, outcome))
}

async fn spawn_turn(
    state: AppState,
    bot_id: String,
    conversation_id: String,
    message: Option<String>,
    ctx: TurnContext,
    want_outcome: bool,
) -> Result<(RunSnapshot, Option<oneshot::Receiver<Result<LoopOutcome>>>)> {
    let trimmed = match message.as_deref() {
        Some(raw) => {
            let t = raw.trim();
            if t.is_empty() {
                return Err(AppError::Validation("message must not be empty".into()));
            }
            Some(t)
        }
        None => None,
    };
    // Verify target bot exists and resolve its provider + reasoning effort before admitting the run.
    let bot = state.bots.get(&bot_id).await?;
    let resolved = state.providers.resolve_for_bot(
        bot.profile_id.as_deref(),
        bot.model.as_deref(),
        bot.effort.as_deref(),
    )?;

    let run_id = Uuid::new_v4().to_string();
    let (snapshot, cancel) = state
        .bus
        .begin_run(
            run_id.clone(),
            bot.id.clone(),
            conversation_id.clone(),
            resolved.provider_label.clone(),
            resolved.model_name.clone(),
        )
        .map_err(AppError::Conflict)?;
    if let Some(parent_cancel) = &ctx.cancel {
        let linked = cancel.clone();
        let parent = parent_cancel.clone();
        tokio::spawn(async move {
            tokio::select! {
                () = parent.cancelled() => linked.cancel(),
                () = linked.cancelled() => {}
            }
        });
    }
    state.cache.cancel(&conversation_id);

    let session =
        match open_session_for_turn(&state, &bot, &conversation_id, trimmed, ctx.allow_bootstrap)
            .await
        {
            Ok(session) => session,
            Err(err) => {
                state
                    .bus
                    .finish_run(&run_id, "failed", Some(err.to_string()));
                return Err(err);
            }
        };
    let _ = state.store.set_status(&conversation_id, "running").await;
    state.bus.emit_changed(&conversation_id);

    tracing::info!(
        %run_id,
        bot_id = %bot.id,
        session_id = %conversation_id,
        "started bot turn"
    );

    let (result_tx, result_rx) = if want_outcome {
        let (tx, rx) = oneshot::channel();
        (Some(tx), Some(rx))
    } else {
        (None, None)
    };

    let pre_expiry_idle = resolved
        .client
        .cache_policy(resolved.model_name.as_deref())
        .pre_expiry_idle;
    tokio::spawn(async move {
        let run_result = execute_turn(
            &state,
            &run_id,
            &bot.id,
            &conversation_id,
            session,
            resolved,
            &ctx,
            cancel.clone(),
        )
        .await;
        let _ = state
            .store
            .set_status(&conversation_id, ctx.final_session_status)
            .await;

        match &run_result {
            Ok((_, estimated_tokens)) => {
                tracing::info!(
                    %run_id,
                    bot_id = %bot.id,
                    session_id = %conversation_id,
                    "completed bot turn"
                );
                state.bus.finish_run(&run_id, "completed", None);
                if ctx.allow_bootstrap
                    && *estimated_tokens > CACHE_IDLE_COMPACT_MIN_TOKENS
                    && let Some(delay) = pre_expiry_idle
                {
                    state.cache.schedule(
                        state.clone(),
                        bot.id.clone(),
                        conversation_id.clone(),
                        delay,
                    );
                }
            }
            Err(_) if cancel.is_cancelled() => {
                tracing::info!(
                    %run_id,
                    bot_id = %bot.id,
                    session_id = %conversation_id,
                    "aborted bot turn"
                );
                state
                    .bus
                    .finish_run(&run_id, "aborted", Some("Aborted by user".into()));
            }
            Err(err) => {
                tracing::warn!(
                    %run_id,
                    bot_id = %bot.id,
                    session_id = %conversation_id,
                    error = %err,
                    "bot turn failed"
                );
                state
                    .bus
                    .finish_run(&run_id, "failed", Some(err.to_string()));
            }
        }

        if let Some(tx) = result_tx {
            let _ = tx.send(run_result.map(|(outcome, _)| outcome));
        }
    });

    Ok((snapshot, result_rx))
}

fn spawn_triage_watcher(
    state: AppState,
    bot_id: String,
    conversation_id: String,
    message_text: String,
    target: SteeredTarget,
) {
    tokio::spawn(async move {
        tokio::select! {
            () = target.steering.wait_drained(target.seq) => return,
            () = state.shutdown.cancelled() => return,
            () = tokio::time::sleep(STEERING_TRIAGE_DELAY) => {}
        }
        if target.steering.is_drained(target.seq) || target.cancel.is_cancelled() {
            return;
        }
        let Ok(bot) = state.bots.get(&bot_id).await else {
            return;
        };
        let Ok(resolved) = state.providers.resolve_for_bot(
            bot.profile_id.as_deref(),
            bot.model.as_deref(),
            bot.effort.as_deref(),
        ) else {
            return;
        };
        let active_tool = state
            .bus
            .get_run(&target.snapshot.id)
            .and_then(|s| s.active_tool);
        let decision = triage_message(
            resolved.client.as_ref(),
            &message_text,
            active_tool.as_deref(),
        )
        .await;
        if decision != TriageDecision::Stop || target.steering.is_drained(target.seq) {
            return;
        }

        tracing::info!(
            run_id = %target.snapshot.id,
            %bot_id,
            %conversation_id,
            "triage classified mid-run user message as stop; cancelling active run"
        );
        state.bus.abort_run(&target.snapshot.id);
        state.bus.wait_idle(&conversation_id).await;
        let ctx = TurnContext::direct_chat(&bot_id);
        let _ = spawn_turn(state, bot_id, conversation_id, None, ctx, false).await;
    });
}

async fn open_session_for_turn(
    state: &AppState,
    bot: &crate::store::BotRecord,
    conversation_id: &str,
    text: Option<&str>,
    allow_bootstrap: bool,
) -> Result<Session> {
    let identity = bot.as_identity();
    let rules = state
        .memory
        .list_rules_for_bot(&bot.id, MEMORY_PROMPT_RULE_LIMIT)
        .await?;
    let plugins = state.plugins.list_plugins().await?;
    let mut session = Session::open(conversation_id, &identity, state.store.clone())
        .await?
        .with_bot_id(&bot.id);
    let target_msg_id = match text {
        Some(raw) => session.push_user_message(raw).await?.id,
        None => session
            .history()
            .last()
            .map(|m| m.id.clone())
            .unwrap_or_default(),
    };

    let snapshot = match session.context_snapshot().cloned() {
        Some(mut existing) => {
            if !target_msg_id.is_empty() && existing.record_delta(&rules, &plugins, &target_msg_id)
            {
                state
                    .store
                    .set_context_snapshot(conversation_id, &existing)
                    .await?;
            }
            existing
        }
        None => {
            let active_skills = state.plugins.list_skills().await?;
            let fresh = ContextSnapshot::capture(&rules, &plugins, &active_skills);
            state
                .store
                .set_context_snapshot(conversation_id, &fresh)
                .await?;
            fresh
        }
    };

    session = session
        .with_memory_context(snapshot.memory_block)
        .with_skills_context(snapshot.skills_block)
        .with_context_deltas(snapshot.deltas);

    if allow_bootstrap {
        let block = bootstrap::context_if_needed(&state.memory, session.history()).await?;
        session = session.with_bootstrap_context(block);
    }
    Ok(session)
}

/// Builds the fixed core tool registry shared between live turns and warm-prefix compaction.
pub(crate) fn build_core_registry(
    state: &AppState,
    bot_id: &str,
    conversation_id: &str,
    _ctx: Option<&TurnContext>,
    on_status: Option<StatusCallback>,
    sandbox: Option<TurnSandbox>,
) -> ToolRegistry {
    let team_runtime = Arc::new(TeamBridge::new(state.clone()));
    let team_tool = TeamTool::new(
        Arc::clone(&team_runtime) as Arc<dyn rushdino_agent::team::TeamRuntime>,
        bot_id,
    );
    let cancel_dispatcher = Arc::clone(&state.task_dispatcher);
    let task_tool = TaskTool::new(state.tasks.clone(), bot_id)
        .with_session(conversation_id)
        .with_team(team_runtime)
        .with_wake(state.task_dispatcher.notify_handle())
        .with_cancel_callback(move |task_id| {
            cancel_dispatcher.cancel_running(task_id);
        });
    let plugin_ctx = PluginContext::new(&state.work_dir, bot_id);
    let mut cfg = BasicToolsConfig::new(&state.work_dir)
        .with_memory(state.memory.clone(), bot_id)
        .with_memory_session(conversation_id, state.store.clone())
        .with_team(team_tool)
        .with_task(task_tool)
        .with_skills(SkillsTool::new(state.plugins.clone()))
        .with_plugin(PluginTool::new(state.plugins.clone(), plugin_ctx))
        .with_routine(state.routines.clone(), bot_id);
    if let Some(cb) = on_status {
        cfg = cfg.with_status_callback(cb);
    }
    if let Some(sbx) = sandbox {
        cfg = cfg.with_sandbox(sbx);
    }
    basic_registry(cfg)
}

#[allow(clippy::too_many_arguments)]
async fn execute_turn(
    state: &AppState,
    run_id: &str,
    bot_id: &str,
    conversation_id: &str,
    mut session: Session,
    resolved: ResolvedTurn,
    ctx: &TurnContext,
    cancel: CancellationToken,
) -> Result<(LoopOutcome, usize)> {
    let input_excerpt = session
        .history()
        .iter()
        .rev()
        .find(|m| m.role == rushdino_common::models::Role::User)
        .map(|m| m.content.clone());
    // Implicit turn grants are derived ONLY from authenticated Operator direct-chat messages,
    // never from assistant messages, tool outputs, background tasks, or routines.
    let operator_text = ctx.allow_bootstrap.then(|| input_excerpt.clone()).flatten();
    let turn_sandbox = state
        .sandbox
        .for_turn(TurnSandboxRequest {
            run_id: run_id.to_owned(),
            bot_id: bot_id.to_owned(),
            conversation_id: conversation_id.to_owned(),
            operator_text: operator_text.clone(),
            strict_background: !ctx.allow_bootstrap,
        })
        .await?;

    let status_bus = Arc::clone(&state.bus);
    let status_run_id = run_id.to_owned();
    let mut team_ctx = ctx.clone();
    team_ctx.cancel = Some(cancel.child_token());
    let registry = build_core_registry(
        state,
        bot_id,
        conversation_id,
        Some(&team_ctx),
        Some(Arc::new(move |line| {
            status_bus.set_status(&status_run_id, line);
        })),
        Some(turn_sandbox),
    );
    let guarded = ToolGuard::for_turn(Arc::new(registry), operator_text, !ctx.allow_bootstrap);
    let tool_defs = guarded.definitions();

    let trace = TraceScope::start(
        state.traces.clone(),
        "turn",
        bot_id,
        Some(conversation_id),
        input_excerpt.as_deref(),
    )
    .await
    .ok();

    let (ev_tx, ev_rx) = mpsc::channel::<LoopEvent>(64);
    let forwarder = tokio::spawn(forward_loop_events(
        Arc::clone(&state.bus),
        run_id.to_owned(),
        conversation_id.to_owned(),
        ev_rx,
    ));

    let steering = ctx
        .allow_bootstrap
        .then(|| state.bus.steering_for(run_id))
        .flatten();
    let loop_cfg = LoopConfig {
        model: resolved.model_name.clone(),
        thinking_level: resolved.thinking_level.clone(),
        compact_threshold: Some(CompactionConfig::threshold_for_window(
            resolved.context_window,
        )),
        steering,
        ..LoopConfig::default()
    };
    let outcome = if let Some(t) = &trace {
        let traced_model = t.wrap_model(
            Arc::clone(&resolved.client),
            resolved.provider_label.clone(),
            resolved.model_name.clone(),
        );
        let traced_tools = t.wrap_tools(guarded);
        session
            .respond(
                &traced_model,
                &traced_tools,
                &loop_cfg,
                Some(&cancel),
                Some(&ev_tx),
            )
            .await
    } else {
        session
            .respond(
                resolved.client.as_ref(),
                &guarded,
                &loop_cfg,
                Some(&cancel),
                Some(&ev_tx),
            )
            .await
    };
    drop(ev_tx);
    let _ = forwarder.await;

    let outcome = match outcome {
        Ok(out) => out,
        Err(err) => {
            if let Some(t) = trace {
                let class = if cancel.is_cancelled() {
                    "cancelled"
                } else {
                    "turn_error"
                };
                t.finish_err(&err.to_string(), Some(class)).await;
            }
            return Err(err);
        }
    };
    let compact_cfg = CompactionConfig {
        model: resolved.model_name.clone(),
        thinking_level: resolved.thinking_level,
        ..CompactionConfig::for_context_window(resolved.context_window)
    };
    let compact_result = if let Some(t) = &trace {
        let traced_model = t.wrap_model(
            Arc::clone(&resolved.client),
            resolved.provider_label.clone(),
            resolved.model_name,
        );
        session
            .compact_with_tools(&traced_model, Some(&tool_defs), &compact_cfg)
            .await
    } else {
        session
            .compact_with_tools(resolved.client.as_ref(), Some(&tool_defs), &compact_cfg)
            .await
    };
    if let Err(err) = compact_result {
        tracing::warn!(%bot_id, %conversation_id, error = %err, "post-turn compaction skipped");
    }
    if let Some(t) = trace {
        t.finish_ok(Some(&outcome.response.content)).await;
    }
    let estimated_tokens = session.estimated_tokens();
    Ok((outcome, estimated_tokens))
}

async fn forward_loop_events(
    bus: Arc<RunBus>,
    run_id: String,
    conversation_id: String,
    mut rx: mpsc::Receiver<LoopEvent>,
) {
    while let Some(ev) = rx.recv().await {
        match ev {
            LoopEvent::TextDelta(text) => bus.emit_delta(
                &conversation_id,
                LiveDelta {
                    run_id: run_id.clone(),
                    text_delta: text,
                    thinking_delta: String::new(),
                    reset: false,
                },
            ),
            LoopEvent::ThinkingDelta(thinking) => bus.emit_delta(
                &conversation_id,
                LiveDelta {
                    run_id: run_id.clone(),
                    text_delta: String::new(),
                    thinking_delta: thinking,
                    reset: false,
                },
            ),
            LoopEvent::DraftReset => bus.emit_delta(
                &conversation_id,
                LiveDelta {
                    run_id: run_id.clone(),
                    text_delta: String::new(),
                    thinking_delta: String::new(),
                    reset: true,
                },
            ),
            LoopEvent::ToolStart { name, .. } => bus.set_active_tool(&run_id, Some(name)),
            LoopEvent::ToolEnd { .. } => bus.set_active_tool(&run_id, None),
        }
    }
}
