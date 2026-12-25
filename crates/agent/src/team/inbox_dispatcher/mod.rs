//! Background worker that auto-processes pending inter-agent inbox messages.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use tokio::time;

use crate::{
    agent_message_store::AgentMessageStore, agent_task_memory::AgentTaskMemory,
    engine::turn_runner::AgentTurnCtx,
};
use rushdino_common::{AppError, Result};

mod dispatch;
mod heartbeat;
mod model_selection;
mod turn;

#[cfg_attr(feature = "test-support", allow(dead_code))]
pub const HEARTBEAT_INTERVAL_SECS: u64 = 15;
#[cfg(not(feature = "test-support"))]
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(HEARTBEAT_INTERVAL_SECS);
#[cfg(feature = "test-support")]
const HEARTBEAT_INTERVAL: Duration = Duration::from_millis(250);

/// Why a teammate's inbox message failed when the operator (or the work it belongs to) was
/// aborted. Not a failure of the teammate: Main is not asked to recover it and auto-pause does
/// not count it.
pub(crate) const OPERATOR_CANCELLED: &str = "cancelled by the operator";
/// The refusal code an inbox turn returns when its run was stopped by an abort.
const RUN_ABORTED_CODE: &str = "inbox_run_aborted";

fn operator_cancelled() -> AppError {
    AppError::Refused {
        kind: rushdino_common::RefusalKind::Conflict,
        code: RUN_ABORTED_CODE,
        message: OPERATOR_CANCELLED.to_owned(),
    }
}

fn is_operator_cancelled(error: &AppError) -> bool {
    matches!(error, AppError::Refused { code, .. } if *code == RUN_ABORTED_CODE)
}

/// Something in a group that waits for the right bot to be picked.
enum GroupRead {
    /// A new message: who speaks about it.
    Post { round: String, post: String },
    /// A part whose owner could not finish it: who takes over.
    Part(String),
}

impl GroupRead {
    /// Names the worker that picks, so one thing is read once at a time.
    fn key(&self) -> String {
        match self {
            Self::Post { round, .. } => format!("group-hearing:{round}"),
            Self::Part(task) => format!("group-hearing:{task}"),
        }
    }
}

pub(crate) struct InboxTask {
    pub task: tokio::task::JoinHandle<()>,
    pub stop: tokio::sync::watch::Sender<bool>,
}

pub struct InboxDispatcher {
    pub turn: AgentTurnCtx,
    pub store: Arc<AgentMessageStore>,
    pub task_memory: Arc<AgentTaskMemory>,
    pub home_dir: PathBuf,
    pub message_notify: Arc<tokio::sync::Notify>,
    pub safety: Arc<crate::safety::Safety>,
    pub background: Option<crate::background_model::BackgroundModels>,
    pub runtime: Option<Arc<crate::runtime::AgentRuntime>>,
    pub processes: Option<Arc<crate::background_processes::BackgroundProcesses>>,
    main_wake: std::sync::Mutex<Option<std::sync::Weak<crate::engine::AgentEngine>>>,
}

impl InboxDispatcher {
    pub fn new(
        turn: AgentTurnCtx,
        store: Arc<AgentMessageStore>,
        task_memory: Arc<AgentTaskMemory>,
        home_dir: PathBuf,
        message_notify: Arc<tokio::sync::Notify>,
        safety: Arc<crate::safety::Safety>,
    ) -> Self {
        Self {
            turn,
            store,
            task_memory,
            home_dir,
            message_notify,
            safety,
            background: None,
            runtime: None,
            processes: None,
            main_wake: std::sync::Mutex::new(None),
        }
    }

    pub fn with_runtime(mut self, runtime: Arc<crate::runtime::AgentRuntime>) -> Self {
        self.runtime = Some(runtime);
        self
    }

    pub fn with_processes(
        mut self,
        processes: Arc<crate::background_processes::BackgroundProcesses>,
    ) -> Self {
        self.processes = Some(processes);
        self
    }

    pub(crate) fn set_engine(&self, engine: std::sync::Weak<crate::engine::AgentEngine>) {
        if let Ok(mut guard) = self.main_wake.lock() {
            *guard = Some(engine);
        }
    }

    pub(super) fn upgrade_engine(&self) -> Option<Arc<crate::engine::AgentEngine>> {
        self.main_wake
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().and_then(std::sync::Weak::upgrade))
    }

    pub(super) fn has_engine(&self) -> bool {
        self.upgrade_engine().is_some()
    }

    pub fn with_background(
        mut self,
        background: crate::background_model::BackgroundModels,
    ) -> Self {
        self.background = Some(background);
        self
    }

    pub(crate) fn start(self: Arc<Self>) -> InboxTask {
        let (stop, mut stopped) = tokio::sync::watch::channel(false);
        let task = tokio::spawn(async move {
            let mut heartbeat = time::interval(HEARTBEAT_INTERVAL);
            heartbeat.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
            let mut workers = tokio::task::JoinSet::<(String, Result<()>)>::new();
            let mut active = HashSet::new();
            let mut worker_names = HashMap::<tokio::task::Id, String>::new();
            let mut last_reconcile: Option<chrono::DateTime<chrono::Utc>> = None;
            loop {
                let mut heartbeat_fired = false;
                tokio::select! {
                    _ = stopped.changed() => {
                        workers.abort_all();
                        while workers.join_next().await.is_some() {}
                        self.reconcile_aborted_queues(&active).await;
                        break;
                    }
                    _ = self.message_notify.notified() => {}
                    _ = heartbeat.tick() => {
                        heartbeat_fired = true;
                    }
                    completed = workers.join_next_with_id(), if !workers.is_empty() => {
                        match completed {
                            Some(Ok((id, (name, result)))) => {
                                worker_names.remove(&id);
                                active.remove(&name);
                                if let Err(error) = result {
                                    tracing::warn!(%error, agent=%name, "inbox worker failed");
                                    if let Err(error) = self.fail_claimed_messages(&name, &error.to_string()).await { tracing::warn!(%error, "inbox failure recovery failed"); }
                                }
                            }
                            Some(Err(error)) => {
                                tracing::error!(%error, "inbox worker panicked");
                                if let Some(name) = worker_names.remove(&error.id()) {
                                    active.remove(&name);
                                    if let Err(error) = self.fail_claimed_messages(&name, "Inbox worker stopped unexpectedly; inspect existing artifacts before retrying.").await { tracing::warn!(%error, "inbox failure recovery failed"); }
                                }
                            }
                            None => {}
                        }
                    }
                }
                if heartbeat_fired {
                    if let Err(error) = crate::groups::rounds::tick(&self.store).await {
                        tracing::warn!(%error, "could not move group rounds on");
                    }
                    let now = chrono::Utc::now();
                    let pool_arc = self.turn.conversation.pool();
                    let pool = pool_arc.as_ref();
                    if let Ok(hb_settings) =
                        crate::heartbeat::HeartbeatSettingsStore::new(pool.clone())
                            .get()
                            .await
                    {
                        if hb_settings.enabled && hb_settings.self_heal_enabled {
                            let interval = chrono::Duration::seconds(
                                hb_settings
                                    .reconcile_interval_secs
                                    .max(crate::heartbeat::MIN_RECONCILE_INTERVAL_SECS),
                            );
                            let due = last_reconcile.is_none_or(|prev| now - prev >= interval);
                            if due {
                                last_reconcile = Some(now);
                                if let Some(runtime) = self.runtime.as_deref() {
                                    match crate::heartbeat::reconcile_stuck_runs(
                                        pool,
                                        &self.store,
                                        runtime,
                                        self.processes.as_deref(),
                                        now,
                                    )
                                    .await
                                    {
                                        Ok(report) => {
                                            for failure in report.failed_messages {
                                                if !self.turn.agent_manager.is_main(&failure.bot_id)
                                                {
                                                    if let Ok(Some(msg)) =
                                                        self.store.get(&failure.message_id).await
                                                    {
                                                        self.notify_of_teammate_failure(
                                                            &failure.bot_id,
                                                            &msg,
                                                            &failure.reason,
                                                        )
                                                        .await;
                                                    }
                                                }
                                            }
                                        }
                                        Err(error) => {
                                            tracing::warn!(%error, "runtime watchdog error");
                                        }
                                    }
                                }
                            }
                        }
                        if hb_settings.enabled {
                            match crate::heartbeat::sweep_and_enqueue_wakes(pool, now, 4).await {
                                Ok(count) if count > 0 => self.store.notify_pending(),
                                Ok(_) => {}
                                Err(error) => {
                                    tracing::warn!(%error, "heartbeat backlog sweep error");
                                }
                            }
                        }
                    }
                    if let Err(error) = self.tick_agent_loops().await {
                        tracing::warn!(%error, "agent loops heartbeat tick error");
                    }
                    if let Err(error) =
                        crate::safety::flush_due_deferred(pool, &self.turn.conversation, now, false)
                            .await
                    {
                        tracing::warn!(%error, "failed to flush deferred proactive deliveries");
                    }
                }
                match self.unread().await {
                    Ok(reads) => {
                        for read in reads {
                            let key = read.key();
                            if !active.insert(key.clone()) {
                                continue;
                            }
                            let dispatcher = self.clone();
                            let worker_key = key.clone();
                            let handle = workers.spawn(async move {
                                let result = dispatcher.hear(&read).await;
                                (key, result)
                            });
                            worker_names.insert(handle.id(), worker_key);
                        }
                    }
                    Err(error) => tracing::warn!(%error, "could not read new group messages"),
                }
                let queue_keys = match self.pending_agents().await {
                    Ok(queue_keys) => queue_keys,
                    Err(error) => {
                        tracing::warn!(%error, "inbox dispatcher poll error");
                        continue;
                    }
                };
                for queue_key in queue_keys {
                    if !active.insert(queue_key.clone()) {
                        continue;
                    }
                    let dispatcher = self.clone();
                    let worker_key = queue_key.clone();
                    let handle = workers.spawn(async move {
                        let result = async {
                            let is_main = dispatcher
                                .turn
                                .agent_manager
                                .is_main(queue_key.split('@').next().unwrap_or_default());
                            let _permit = if queue_key.ends_with("@heartbeat") {
                                Some(dispatcher.safety.follow_up_gate.acquire().await)
                            } else if is_main {
                                None
                            } else {
                                Some(dispatcher.safety.inbox_gate.acquire().await)
                            };
                            dispatcher.process_agent(&queue_key).await
                        }
                        .await;
                        (queue_key, result)
                    });
                    worker_names.insert(handle.id(), worker_key);
                }
            }
        });
        InboxTask { task, stop }
    }

    /// Everything in the groups that waits for someone to be picked.
    async fn unread(&self) -> Result<Vec<GroupRead>> {
        let pool = self.store.pool();
        let posts = crate::groups::hearing::waiting(pool).await?;
        let parts = crate::groups::parts::ownerless(pool).await?;
        Ok(posts
            .into_iter()
            .map(|(round, post)| GroupRead::Post { round, post })
            .chain(parts.into_iter().map(GroupRead::Part))
            .collect())
    }

    async fn hear(&self, read: &GroupRead) -> Result<()> {
        use crate::groups::hearing;
        let reader = hearing::Listening {
            jev: self.upgrade_engine().and_then(|engine| engine.jev()),
            models: self.background.clone(),
            agents: self.turn.agent_manager.clone(),
            spans: self.turn.spans.clone(),
        };
        match read {
            GroupRead::Post { round, post } => {
                hearing::listen(&self.store, &reader, round, post).await
            }
            GroupRead::Part(task) => hearing::reassign(&self.store, &reader, task).await,
        }
    }

    pub async fn tick_agent_loops(&self) -> Result<usize> {
        let store = crate::agent_loops::AgentLoopStore::new(self.turn.conversation.pool().clone());
        store
            .dispatch_due_with_safety(
                self.turn.agent_manager.as_ref(),
                self.store.as_ref(),
                self.safety.as_ref(),
                self.background.as_ref(),
                chrono::Utc::now(),
            )
            .await
    }

    #[cfg(test)]
    async fn poll_once(&self) -> Result<()> {
        for read in self.unread().await? {
            self.hear(&read).await?;
        }
        for queue_key in self.pending_agents().await? {
            self.process_agent(&queue_key).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "inbox_dispatcher_tests.rs"]
mod tests;
