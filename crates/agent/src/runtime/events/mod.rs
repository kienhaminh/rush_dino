//! Route durable wake events into the bot runtime. Board leases are scheduled separately.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use tokio::time;

use crate::{agent_message_store::AgentMessageStore, engine::turn_runner::AgentTurnCtx};
use rushdino_common::{AppError, Result};

mod dispatch;
mod heartbeat;
mod model_selection;
mod schedule;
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

pub(crate) struct EventWorker {
    pub task: tokio::task::JoinHandle<()>,
    pub stop: tokio::sync::watch::Sender<bool>,
}

pub struct BotEvents {
    pub turn: AgentTurnCtx,
    pub store: Arc<AgentMessageStore>,

    pub home_dir: PathBuf,
    pub message_notify: Arc<tokio::sync::Notify>,
    pub safety: Arc<crate::safety::Safety>,
    pub background: Option<crate::background_model::BackgroundModels>,
    pub runtime: Option<Arc<crate::runtime::AgentRuntime>>,
    pub processes: Option<Arc<crate::background_processes::BackgroundProcesses>>,
    engine: std::sync::Mutex<Option<std::sync::Weak<crate::engine::AgentEngine>>>,
}

impl BotEvents {
    pub fn new(
        turn: AgentTurnCtx,
        store: Arc<AgentMessageStore>,

        home_dir: PathBuf,
        message_notify: Arc<tokio::sync::Notify>,
        safety: Arc<crate::safety::Safety>,
    ) -> Self {
        Self {
            turn,
            store,

            home_dir,
            message_notify,
            safety,
            background: None,
            runtime: None,
            processes: None,
            engine: std::sync::Mutex::new(None),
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
        if let Ok(mut guard) = self.engine.lock() {
            *guard = Some(engine);
        }
    }

    pub(super) fn upgrade_engine(&self) -> Option<Arc<crate::engine::AgentEngine>> {
        self.engine
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().and_then(std::sync::Weak::upgrade))
    }

    pub fn with_background(
        mut self,
        background: crate::background_model::BackgroundModels,
    ) -> Self {
        self.background = Some(background);
        self
    }

    pub(crate) fn start(self: Arc<Self>) -> EventWorker {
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
                    self.tick(&mut last_reconcile).await;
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
                            let _permit = if queue_key.ends_with("@heartbeat") {
                                Some(dispatcher.safety.follow_up_gate.acquire().await)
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
        EventWorker { task, stop }
    }

    #[cfg(test)]
    async fn poll_once(&self) -> Result<()> {
        for queue_key in self.pending_agents().await? {
            self.process_agent(&queue_key).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
