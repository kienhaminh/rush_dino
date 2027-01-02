//! Event-driven task dispatcher: matches open tasks to idle peers, atomically claims, runs
//! isolated task sessions, and reports results back to the task creator's conversation.
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use rushdino_agent::{
    constants::{BACKGROUND_MAX_TOKENS, MEMORY_PROMPT_RULE_LIMIT},
    guard::ToolGuard,
    memory::format_memory_block,
    plugin::format_skills_block,
    react_loop::LoopConfig,
    sandbox::TurnSandboxRequest,
    session::{CompactionConfig, Session},
    task::{Task, TaskStatus, match_peer},
    team::BotInfo,
    trace::TraceScope,
};
use rushdino_common::models::{DESKTOP_CONVERSATION_ID, Message, Role};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::runner::build_core_registry;
use crate::{constants::MAIN_BOT_ID, state::AppState, store::BotRecord};

struct ActiveState {
    bots: HashSet<String>,
    tasks: HashMap<String, CancellationToken>,
    resources: HashMap<String, Vec<String>>,
}

/// Coordinates event-driven task dispatch, per-bot concurrency guards, exclusive resource locks,
/// active task cancellation, and unmatched-task deduplication across roster changes.
pub struct TaskDispatcher {
    notify: Arc<Notify>,
    roster_version: AtomicU64,
    active: Mutex<ActiveState>,
    unmatched: Mutex<HashMap<String, (u64, String)>>,
}

impl Default for TaskDispatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl TaskDispatcher {
    pub fn new() -> Self {
        Self {
            notify: Arc::new(Notify::new()),
            roster_version: AtomicU64::new(1),
            active: Mutex::new(ActiveState {
                bots: HashSet::new(),
                tasks: HashMap::new(),
                resources: HashMap::new(),
            }),
            unmatched: Mutex::new(HashMap::new()),
        }
    }

    pub fn notify_handle(&self) -> Arc<Notify> {
        Arc::clone(&self.notify)
    }

    /// Wakes the background dispatcher to evaluate open tasks.
    pub fn wake(&self) {
        self.notify.notify_one();
    }

    /// Increments the bot-roster version (on bot create/update) and wakes the dispatcher so
    /// previously unmatched open tasks are reconsidered.
    pub fn bump_roster(&self) {
        self.roster_version.fetch_add(1, Ordering::AcqRel);
        self.notify.notify_one();
    }

    /// Cancels the running execution token for `task_id`, if active.
    pub fn cancel_running(&self, task_id: &str) {
        if let Some(token) = self
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .tasks
            .get(task_id)
            .cloned()
        {
            token.cancel();
        }
    }

    fn roster_version(&self) -> u64 {
        self.roster_version.load(Ordering::Acquire)
    }

    fn is_bot_busy(&self, bot_id: &str) -> bool {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .bots
            .contains(bot_id)
    }

    fn has_resource_conflict(&self, resources: &[String]) -> bool {
        if resources.is_empty() {
            return false;
        }
        let guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .resources
            .values()
            .any(|held| Task::resources_overlap(held, resources))
    }

    fn reserve(
        &self,
        bot_id: &str,
        task_id: &str,
        resources: &[String],
        parent: &CancellationToken,
    ) -> Option<CancellationToken> {
        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        if guard.bots.contains(bot_id) {
            return None;
        }
        if !resources.is_empty()
            && guard
                .resources
                .values()
                .any(|held| Task::resources_overlap(held, resources))
        {
            return None;
        }
        let token = parent.child_token();
        guard.bots.insert(bot_id.to_owned());
        guard.tasks.insert(task_id.to_owned(), token.clone());
        if !resources.is_empty() {
            guard
                .resources
                .insert(task_id.to_owned(), resources.to_vec());
        }
        Some(token)
    }

    fn release(&self, bot_id: &str, task_id: &str) {
        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        guard.bots.remove(bot_id);
        guard.tasks.remove(task_id);
        guard.resources.remove(task_id);
    }

    fn is_unmatched_cached(&self, task_id: &str, version: u64, updated_at: &str) -> bool {
        self.unmatched
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(task_id)
            .is_some_and(|(v, ts)| *v == version && ts == updated_at)
    }

    fn mark_unmatched(&self, task_id: &str, version: u64, updated_at: String) {
        self.unmatched
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(task_id.to_owned(), (version, updated_at));
    }

    fn clear_unmatched(&self, task_id: &str) {
        self.unmatched
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(task_id);
    }
}

/// Starts the event-driven task dispatcher woken by `state.task_dispatcher`.
/// Drains any open tasks on startup and exits cleanly on `state.shutdown`.
pub fn start_tasks(state: AppState) {
    tokio::spawn(async move {
        let notify = state.task_dispatcher.notify_handle();
        dispatch_once(&state).await;
        loop {
            tokio::select! {
                () = state.shutdown.cancelled() => break,
                () = notify.notified() => {
                    dispatch_once(&state).await;
                }
            }
        }
    });
}

async fn dispatch_once(state: &AppState) {
    if !state.chat_ready() || state.shutdown.is_cancelled() {
        return;
    }
    let open = match state.tasks.ready_open_tasks().await {
        Ok(list) => list,
        Err(err) => {
            tracing::warn!(error = %err, "failed to load ready open tasks");
            return;
        }
    };
    if open.is_empty() {
        return;
    }
    let bots = match state.bots.list().await {
        Ok(list) => list,
        Err(err) => {
            tracing::warn!(error = %err, "failed to load bots for task dispatch");
            return;
        }
    };
    let roster_ver = state.task_dispatcher.roster_version();

    for task in open {
        if state.shutdown.is_cancelled() {
            break;
        }
        if state.task_dispatcher.has_resource_conflict(&task.resources) {
            continue;
        }
        let updated_key = task.updated_at.to_rfc3339();
        if task.assigned_to.is_none()
            && state
                .task_dispatcher
                .is_unmatched_cached(&task.id, roster_ver, &updated_key)
        {
            continue;
        }

        let candidates: Vec<BotInfo> = bots
            .iter()
            .filter(|b| !state.task_dispatcher.is_bot_busy(&b.id))
            .filter(|b| match &task.assigned_to {
                Some(target) => b.id == *target,
                None => b.id != task.created_by,
            })
            .map(|b| BotInfo {
                is_default: b.is_default(),
                id: b.id.clone(),
                name: b.name.clone(),
                instructions: b.instructions.clone(),
                permissions: b.permissions.clone(),
            })
            .collect();

        if candidates.is_empty() {
            continue;
        }

        let chosen_id = if let Some(target) = &task.assigned_to {
            Some(target.clone())
        } else {
            let Ok(resolved) = state.providers.resolve_for_bot(None, None, None) else {
                continue;
            };
            match match_peer(
                resolved.client.as_ref(),
                &task,
                &candidates,
                resolved.model_name,
            )
            .await
            {
                Ok(choice) => choice,
                Err(err) => {
                    tracing::warn!(task_id = %task.id, error = %err, "task peer matcher failed");
                    continue;
                }
            }
        };

        let Some(bot_id) = chosen_id else {
            state
                .task_dispatcher
                .mark_unmatched(&task.id, roster_ver, updated_key);
            continue;
        };

        let Some(bot) = bots.iter().find(|b| b.id == bot_id).cloned() else {
            continue;
        };

        let Some(cancel) =
            state
                .task_dispatcher
                .reserve(&bot.id, &task.id, &task.resources, &state.shutdown)
        else {
            continue;
        };

        let session_id = format!("task:{}", task.id);
        match state.tasks.claim(&task.id, &bot.id, &session_id).await {
            Ok(Some(claimed)) => {
                state.task_dispatcher.clear_unmatched(&task.id);
                let exec_state = state.clone();
                tokio::spawn(async move {
                    execute_task(exec_state, claimed, bot, cancel).await;
                });
            }
            Ok(None) => {
                state.task_dispatcher.release(&bot.id, &task.id);
            }
            Err(err) => {
                tracing::warn!(task_id = %task.id, bot_id = %bot.id, error = %err, "failed to claim task");
                state.task_dispatcher.release(&bot.id, &task.id);
            }
        }
    }
}

async fn execute_task(state: AppState, task: Task, bot: BotRecord, cancel: CancellationToken) {
    let session_id = task
        .session_id
        .clone()
        .unwrap_or_else(|| format!("task:{}", task.id));

    let run_result = run_task_session(&state, &task, &bot, &session_id, &cancel).await;

    // Reconcile final task status if the peer didn't already call task(complete/block).
    if let Ok(Some(current)) = state.tasks.get(&task.id).await
        && current.status == TaskStatus::InProgress
    {
        match &run_result {
            Ok(reply) => {
                let summary = if reply.trim().is_empty() {
                    "Completed."
                } else {
                    reply.trim()
                };
                let _ = state.tasks.complete(&task.id, &bot.id, summary).await;
            }
            Err(_) if cancel.is_cancelled() => {
                let _ = state.tasks.cancel(&task.id).await;
            }
            Err(err) => {
                let _ = state.tasks.block(&task.id, &bot.id, &err.to_string()).await;
            }
        }
    }

    if let Ok(Some(final_task)) = state.tasks.get(&task.id).await
        && matches!(final_task.status, TaskStatus::Done | TaskStatus::Blocked)
        && let Err(err) = deliver_task_report(&state, &final_task, &bot).await
    {
        tracing::warn!(
            task_id = %final_task.id,
            bot_id = %bot.id,
            error = %err,
            "failed to deliver task report"
        );
    }

    state.task_dispatcher.release(&bot.id, &task.id);
    // Newly idle peer checks for any remaining matching open tasks.
    state.task_dispatcher.wake();
}

async fn run_task_session(
    state: &AppState,
    task: &Task,
    bot: &BotRecord,
    session_id: &str,
    cancel: &CancellationToken,
) -> rushdino_common::Result<String> {
    let resolved = state.providers.resolve_for_bot(
        bot.profile_id.as_deref(),
        bot.model.as_deref(),
        bot.effort.as_deref(),
    )?;

    state
        .store
        .ensure_bot_session(session_id, &bot.id, &task.title)
        .await?;
    let _ = state.store.set_status(session_id, "running").await;

    let trace = TraceScope::start(
        state.traces.clone(),
        "task",
        &bot.id,
        Some(session_id),
        Some(&task.title),
    )
    .await
    .ok();
    if let Some(t) = &trace {
        let _ = state.tasks.set_trace(&task.id, t.trace_id()).await;
    }

    let rules = state
        .memory
        .list_rules_for_bot(&bot.id, MEMORY_PROMPT_RULE_LIMIT)
        .await?;
    let active_skills = state.plugins.list_skills().await?;
    let identity = bot.as_identity();
    let mut session = Session::open(session_id, &identity, state.store.clone())
        .await?
        .with_bot_id(&bot.id)
        .with_memory_context(format_memory_block(&rules))
        .with_skills_context(format_skills_block(&active_skills));

    let turn_sandbox = state
        .sandbox
        .for_turn(TurnSandboxRequest {
            run_id: format!("task:{}:{}", task.id, Uuid::new_v4()),
            bot_id: bot.id.clone(),
            conversation_id: session_id.to_owned(),
            operator_text: None,
            strict_background: true,
        })
        .await?;
    let registry = build_core_registry(state, &bot.id, session_id, None, None, Some(turn_sandbox));
    let guarded = ToolGuard::for_turn(Arc::new(registry), None, true);
    let loop_cfg = LoopConfig {
        model: resolved.model_name.clone(),
        thinking_level: resolved.thinking_level.clone(),
        compact_threshold: Some(CompactionConfig::threshold_for_window(
            resolved.context_window,
        )),
        max_total_tokens: Some(BACKGROUND_MAX_TOKENS),
        ..LoopConfig::default()
    };
    let deps = state
        .tasks
        .completed_dependencies(task)
        .await
        .unwrap_or_default();
    let prompt = task.execution_prompt_with_deps(&deps);

    let outcome = if let Some(t) = &trace {
        let traced_model = t.wrap_model(
            Arc::clone(&resolved.client),
            resolved.provider_label.clone(),
            resolved.model_name.clone(),
        );
        let traced_tools = t.wrap_tools(guarded);
        session
            .send(
                &prompt,
                &traced_model,
                &traced_tools,
                &loop_cfg,
                Some(cancel),
                None,
            )
            .await
    } else {
        session
            .send(
                &prompt,
                resolved.client.as_ref(),
                &guarded,
                &loop_cfg,
                Some(cancel),
                None,
            )
            .await
    };

    match outcome {
        Ok(out) => {
            let _ = state.store.set_status(session_id, "completed").await;
            let reply = out.response.content.trim().to_owned();
            if let Some(t) = trace {
                t.finish_ok(Some(&reply)).await;
            }
            Ok(reply)
        }
        Err(err) => {
            let _ = state.store.set_status(session_id, "failed").await;
            let class = if cancel.is_cancelled() {
                "cancelled"
            } else {
                "task_error"
            };
            if let Some(t) = trace {
                t.finish_err(&err.to_string(), Some(class)).await;
            }
            Err(err)
        }
    }
}

async fn deliver_task_report(
    state: &AppState,
    task: &Task,
    worker: &BotRecord,
) -> rushdino_common::Result<()> {
    let target_bot = if task.created_by != "user" {
        state.bots.get(&task.created_by).await.ok()
    } else {
        None
    };
    let (chat_bot_id, chat_title) = match target_bot {
        Some(creator) => (creator.id, creator.name),
        None => (worker.id.clone(), worker.name.clone()),
    };
    let chat_id = if chat_bot_id == MAIN_BOT_ID {
        DESKTOP_CONVERSATION_ID.to_owned()
    } else {
        format!("bot:{chat_bot_id}")
    };

    let body = match task.status {
        TaskStatus::Done => {
            let detail = task.result.as_deref().unwrap_or("Done.").trim();
            format!("{} finished \"{}\": {detail}", worker.name, task.title)
        }
        TaskStatus::Blocked => {
            let reason = task.error.as_deref().unwrap_or("Blocked.").trim();
            format!(
                "{} hit a blocker on \"{}\": {reason}",
                worker.name, task.title
            )
        }
        _ => return Ok(()),
    };

    state
        .store
        .ensure_bot_session(&chat_id, &chat_bot_id, &chat_title)
        .await?;
    let msg = Message::new(Uuid::new_v4().to_string(), Role::Assistant, body);
    state
        .store
        .append_for_bot(&chat_id, &chat_bot_id, &[msg])
        .await?;
    state.bus.emit_changed(&chat_id);
    Ok(())
}
