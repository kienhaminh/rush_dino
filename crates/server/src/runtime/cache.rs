//! Single-worker min-heap scheduler for pre-expiry idle compaction across all conversations.
use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap},
    sync::{Arc, Mutex},
    time::Duration,
};

use rushdino_agent::{
    react_loop::ToolExecutor,
    session::{CompactionConfig, Session},
    trace::TraceScope,
};
use rushdino_common::Result;
use tokio::{
    sync::{Notify, Semaphore},
    time::Instant,
};

use crate::{
    constants::{CACHE_COMPACT_MAX_CONCURRENT, CACHE_IDLE_COMPACT_MIN_TOKENS},
    runtime::runner::build_core_registry,
    state::AppState,
};

struct ScheduledEntry {
    gen_id: u64,
    bot_id: String,
    min_tokens: usize,
}

#[derive(Default)]
struct SchedulerState {
    entries: HashMap<String, ScheduledEntry>,
    deadlines: BinaryHeap<Reverse<(Instant, u64, String)>>,
    next_gen: u64,
    worker_started: bool,
}

struct SchedulerInner {
    state: Mutex<SchedulerState>,
    wakeup: Notify,
    permits: Arc<Semaphore>,
}

/// Manages pre-expiry idle compaction for all conversations using a single background worker
/// task and a min-heap of deadlines, bounded by [`CACHE_COMPACT_MAX_CONCURRENT`].
pub struct CacheScheduler {
    inner: Arc<SchedulerInner>,
}

impl Default for CacheScheduler {
    fn default() -> Self {
        Self::new()
    }
}

impl CacheScheduler {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(SchedulerInner {
                state: Mutex::new(SchedulerState::default()),
                wakeup: Notify::new(),
                permits: Arc::new(Semaphore::new(CACHE_COMPACT_MAX_CONCURRENT)),
            }),
        }
    }

    /// Cancels any pending idle compaction deadline for `conversation_id`.
    pub fn cancel(&self, conversation_id: &str) {
        let removed = self
            .inner
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .remove(conversation_id)
            .is_some();
        if removed {
            self.inner.wakeup.notify_one();
        }
    }

    /// Number of conversations currently awaiting a pre-expiry idle compaction deadline.
    pub fn pending_count(&self) -> usize {
        self.inner
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .len()
    }

    /// Schedules idle pre-expiry compaction after `delay` using the default token threshold.
    pub fn schedule(
        &self,
        state: AppState,
        bot_id: String,
        conversation_id: String,
        delay: Duration,
    ) {
        self.schedule_with_threshold(
            state,
            bot_id,
            conversation_id,
            delay,
            CACHE_IDLE_COMPACT_MIN_TOKENS,
        );
    }

    /// Schedules a one-shot idle pre-expiry compaction after `delay` when estimated session tokens
    /// exceed `min_tokens`. Replaces any previous deadline for `conversation_id`.
    pub fn schedule_with_threshold(
        &self,
        state: AppState,
        bot_id: String,
        conversation_id: String,
        delay: Duration,
        min_tokens: usize,
    ) {
        let deadline = Instant::now() + delay;
        let should_spawn = {
            let mut guard = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.next_gen += 1;
            let gen_id = guard.next_gen;
            guard.entries.insert(
                conversation_id.clone(),
                ScheduledEntry {
                    gen_id,
                    bot_id,
                    min_tokens,
                },
            );
            guard
                .deadlines
                .push(Reverse((deadline, gen_id, conversation_id)));
            let spawn = !guard.worker_started;
            guard.worker_started = true;
            spawn
        };
        if should_spawn {
            let inner = Arc::clone(&self.inner);
            tokio::spawn(run_scheduler_loop(inner, state));
        } else {
            self.inner.wakeup.notify_one();
        }
    }
}

async fn run_scheduler_loop(inner: Arc<SchedulerInner>, state: AppState) {
    let shutdown = state.shutdown.clone();
    loop {
        enum NextAction {
            Fire {
                conversation_id: String,
                bot_id: String,
                min_tokens: usize,
            },
            WaitUntil(Instant),
            WaitEmpty,
        }

        let action = {
            let mut guard = inner.state.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            loop {
                let Some(Reverse((deadline, gen_id, conv_id))) = guard.deadlines.peek().cloned()
                else {
                    break NextAction::WaitEmpty;
                };
                // Drop stale or cancelled heap entries lazily in O(log n).
                let is_live = guard
                    .entries
                    .get(&conv_id)
                    .is_some_and(|e| e.gen_id == gen_id);
                if !is_live {
                    guard.deadlines.pop();
                    continue;
                }
                if deadline <= now {
                    guard.deadlines.pop();
                    let entry = guard.entries.remove(&conv_id).expect("verified live entry");
                    break NextAction::Fire {
                        conversation_id: conv_id,
                        bot_id: entry.bot_id,
                        min_tokens: entry.min_tokens,
                    };
                }
                break NextAction::WaitUntil(deadline);
            }
        };

        match action {
            NextAction::Fire {
                conversation_id,
                bot_id,
                min_tokens,
            } => {
                let st = state.clone();
                let permits = Arc::clone(&inner.permits);
                tokio::spawn(async move {
                    let Ok(_permit) = permits.acquire_owned().await else {
                        return;
                    };
                    run_idle_compaction(&st, &bot_id, &conversation_id, min_tokens).await;
                });
            }
            NextAction::WaitUntil(deadline) => {
                tokio::select! {
                    () = shutdown.cancelled() => break,
                    () = inner.wakeup.notified() => {}
                    () = tokio::time::sleep_until(deadline) => {}
                }
            }
            NextAction::WaitEmpty => {
                tokio::select! {
                    () = shutdown.cancelled() => break,
                    () = inner.wakeup.notified() => {}
                }
            }
        }
    }
}

async fn compact_session_warm(
    state: &AppState,
    bot_id: &str,
    conversation_id: &str,
    min_tokens: usize,
) -> Result<bool> {
    let bot = state.bots.get(bot_id).await?;
    let resolved = state.providers.resolve_for_bot(
        bot.profile_id.as_deref(),
        bot.model.as_deref(),
        bot.effort.as_deref(),
    )?;

    let identity = bot.as_identity();
    let mut session = Session::open(conversation_id, &identity, state.store.clone())
        .await?
        .with_bot_id(&bot.id);
    if let Some(snapshot) = session.context_snapshot().cloned() {
        session = session
            .with_memory_context(snapshot.memory_block)
            .with_skills_context(snapshot.skills_block)
            .with_context_deltas(snapshot.deltas);
    }

    let registry = build_core_registry(state, bot_id, conversation_id, None, None, None);
    let tool_defs = registry.definitions();
    let cfg = CompactionConfig {
        max_tokens: min_tokens,
        model: resolved.model_name,
        thinking_level: resolved.thinking_level,
        ..CompactionConfig::default()
    };

    let trace = TraceScope::start(
        state.traces.clone(),
        "compaction",
        bot_id,
        Some(conversation_id),
        None,
    )
    .await
    .ok();
    let result = if let Some(t) = &trace {
        let traced_model = t.wrap_model(
            resolved.client.clone(),
            resolved.provider_label.clone(),
            cfg.model.clone(),
        );
        session
            .compact_with_tools(&traced_model, Some(&tool_defs), &cfg)
            .await
    } else {
        session
            .compact_with_tools(resolved.client.as_ref(), Some(&tool_defs), &cfg)
            .await
    };

    match result {
        Ok(compacted) => {
            if let Some(t) = trace {
                if compacted {
                    t.finish_ok(None).await;
                } else {
                    t.discard().await;
                }
            }
            if compacted {
                state.bus.emit_changed(conversation_id);
            }
            Ok(compacted)
        }
        Err(err) => {
            if let Some(t) = trace {
                t.finish_err(&err.to_string(), Some("compaction_error"))
                    .await;
            }
            Err(err)
        }
    }
}

async fn run_idle_compaction(
    state: &AppState,
    bot_id: &str,
    conversation_id: &str,
    min_tokens: usize,
) {
    if state.bus.active_run_for(conversation_id).is_some() {
        return;
    }
    match compact_session_warm(state, bot_id, conversation_id, min_tokens).await {
        Ok(true) => {
            tracing::info!(
                %bot_id,
                session_id = %conversation_id,
                "pre-expiry idle compaction completed using warm cache prefix"
            );
        }
        Ok(false) => {}
        Err(err) => {
            tracing::warn!(
                %bot_id,
                session_id = %conversation_id,
                error = %err,
                "pre-expiry idle compaction skipped"
            );
        }
    }
}
