//! Background routine scheduler and shared isolated-session executor.
use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
};

use chrono::Utc;
use rushdino_agent::{
    constants::{BACKGROUND_MAX_TOKENS, MEMORY_PROMPT_RULE_LIMIT, ROUTINE_NO_UPDATE_SENTINEL},
    guard::ToolGuard,
    memory::format_memory_block,
    plugin::format_skills_block,
    react_loop::LoopConfig,
    routine::RoutineRun,
    sandbox::TurnSandboxRequest,
    session::{CompactionConfig, Session},
    trace::TraceScope,
};
use rushdino_common::{
    AppError, Result,
    models::{DESKTOP_CONVERSATION_ID, Message, Role},
};
use uuid::Uuid;

use super::runner::build_core_registry;
use crate::{
    constants::{MAIN_BOT_ID, ROUTINE_POLL_INTERVAL},
    state::AppState,
};

/// Starts the background loop that polls due routines and executes them concurrently without
/// allowing two runs of the same routine to overlap. Exits promptly on `state.shutdown`.
pub(crate) fn start_routines(state: AppState) {
    let active = Arc::new(Mutex::new(HashSet::<String>::new()));
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(ROUTINE_POLL_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = state.shutdown.cancelled() => break,
                _ = interval.tick() => {
                    dispatch_due(&state, &active).await;
                }
            }
        }
    });
}

async fn dispatch_due(state: &AppState, active: &Arc<Mutex<HashSet<String>>>) {
    if !state.chat_ready() {
        return;
    }
    let due = match state.routines.due_routines(Utc::now()).await {
        Ok(list) => list,
        Err(err) => {
            tracing::warn!(error = %err, "failed to load due routines");
            return;
        }
    };
    for routine in due {
        let inserted = active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(routine.id.clone());
        if !inserted {
            continue;
        }
        let st = state.clone();
        let active_ref = Arc::clone(active);
        let routine_id = routine.id.clone();
        tokio::spawn(async move {
            let res = run_routine(&st, &routine_id).await;
            active_ref
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&routine_id);
            match res {
                Ok(run) => tracing::info!(
                    routine_id = %run.routine_id,
                    run_id = %run.id,
                    bot_id = %run.bot_id,
                    status = %run.status,
                    "scheduled routine run finished"
                ),
                Err(err) => tracing::warn!(
                    %routine_id,
                    error = %err,
                    "scheduled routine run failed"
                ),
            }
        });
    }
}

/// Executes one routine in an isolated background session, records trace & run history, and
/// delivers any natural update directly into the owning bot's chat conversation.
pub(crate) async fn run_routine(state: &AppState, routine_id: &str) -> Result<RoutineRun> {
    let routine = state
        .routines
        .get(routine_id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("routine '{routine_id}' not found")))?;
    let bot = state.bots.get(&routine.bot_id).await?;
    let resolved = state.providers.resolve_for_bot(
        bot.profile_id.as_deref(),
        bot.model.as_deref(),
        bot.effort.as_deref(),
    )?;

    let last_summary = state.routines.latest_summary(&routine.id).await?;
    let bg_session_id = format!("routine:{}:{}", routine.id, Uuid::new_v4());
    state
        .store
        .ensure_bot_session(&bg_session_id, &bot.id, &routine.name)
        .await?;
    let _ = state.store.set_status(&bg_session_id, "running").await;

    let run = state
        .routines
        .start_run(&routine.id, &bot.id, &bg_session_id)
        .await?;
    let trace = TraceScope::start(
        state.traces.clone(),
        "routine",
        &bot.id,
        Some(&bg_session_id),
        Some(&routine.name),
    )
    .await
    .ok();
    let trace_id = trace.as_ref().map(|t| t.trace_id().to_owned());

    let rules = state
        .memory
        .list_rules_for_bot(&bot.id, MEMORY_PROMPT_RULE_LIMIT)
        .await?;
    let active_skills = state.plugins.list_skills().await?;
    let identity = bot.as_identity();
    let mut session = Session::open(&bg_session_id, &identity, state.store.clone())
        .await?
        .with_bot_id(&bot.id)
        .with_memory_context(format_memory_block(&rules))
        .with_skills_context(format_skills_block(&active_skills));

    let turn_sandbox = state
        .sandbox
        .for_turn(TurnSandboxRequest {
            run_id: run.id.clone(),
            bot_id: bot.id.clone(),
            conversation_id: bg_session_id.clone(),
            operator_text: None,
            strict_background: true,
        })
        .await?;
    let registry = build_core_registry(
        state,
        &bot.id,
        &bg_session_id,
        None,
        None,
        Some(turn_sandbox),
    );
    let guarded = ToolGuard::for_turn(Arc::new(registry), None, true);
    let trigger = routine.trigger_prompt(last_summary.as_deref());
    let loop_cfg = LoopConfig {
        model: resolved.model_name.clone(),
        thinking_level: resolved.thinking_level.clone(),
        compact_threshold: Some(CompactionConfig::threshold_for_window(
            resolved.context_window,
        )),
        max_total_tokens: Some(BACKGROUND_MAX_TOKENS),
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
            .send(
                &trigger,
                &traced_model,
                &traced_tools,
                &loop_cfg,
                Some(&state.shutdown),
                None,
            )
            .await
    } else {
        session
            .send(
                &trigger,
                resolved.client.as_ref(),
                &guarded,
                &loop_cfg,
                Some(&state.shutdown),
                None,
            )
            .await
    };

    let now = Utc::now();
    match outcome {
        Ok(out) => {
            let _ = state.store.set_status(&bg_session_id, "completed").await;
            let reply = out.response.content.trim();
            let quiet_suppressed =
                routine.quiet_if_empty && (reply.is_empty() || reply == ROUTINE_NO_UPDATE_SENTINEL);
            let delivered = (!reply.is_empty() && !quiet_suppressed).then_some(reply);

            if let Some(text) = delivered {
                deliver_to_bot_chat(state, &bot.id, &bot.name, text).await?;
            }
            if let Some(t) = trace {
                t.finish_ok(delivered).await;
            }
            state
                .routines
                .finish_run(
                    &run.id,
                    &routine.id,
                    trace_id.as_deref(),
                    "ok",
                    delivered,
                    None,
                    now,
                )
                .await
        }
        Err(err) => {
            let _ = state.store.set_status(&bg_session_id, "failed").await;
            let err_msg = err.to_string();
            if let Some(t) = trace {
                t.finish_err(&err_msg, Some("routine_error")).await;
            }
            let _ = state
                .routines
                .finish_run(
                    &run.id,
                    &routine.id,
                    trace_id.as_deref(),
                    "error",
                    None,
                    Some(&err_msg),
                    now,
                )
                .await;
            Err(err)
        }
    }
}

async fn deliver_to_bot_chat(
    state: &AppState,
    bot_id: &str,
    bot_name: &str,
    content: &str,
) -> Result<()> {
    let chat_id = if bot_id == MAIN_BOT_ID {
        DESKTOP_CONVERSATION_ID.to_owned()
    } else {
        format!("bot:{bot_id}")
    };
    state
        .store
        .ensure_bot_session(&chat_id, bot_id, bot_name)
        .await?;
    let msg = Message::new(Uuid::new_v4().to_string(), Role::Assistant, content);
    state.store.append_for_bot(&chat_id, bot_id, &[msg]).await?;
    state.bus.emit_changed(&chat_id);
    Ok(())
}
