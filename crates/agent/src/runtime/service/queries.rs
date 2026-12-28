use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use tokio::sync::Notify;

use rushdino_common::Result;

use crate::runtime::{RunDetail, RunListFilter, RunSnapshot};

use super::AgentRuntime;

impl AgentRuntime {
    /// Hides a run outside the caller's session reach.
    pub async fn ensure_sees_run(
        &self,
        run_id: &str,
        caller: Option<&crate::caller::Caller>,
    ) -> Result<()> {
        let reach = crate::caller::SessionReach::of(caller);
        if reach.all {
            return Ok(());
        }
        self.get_run(run_id).await?;
        Err(rushdino_common::AppError::NotFound("run not found".into()))
    }

    pub async fn wait_for_run(
        &self,
        run_id: &str,
        timeout: Duration,
        require_terminal: bool,
    ) -> Result<RunSnapshot> {
        let started = Instant::now();
        let waiter = self.waiter_for(run_id).await;
        let result = loop {
            // Registered before the state is read, so a change in between is not missed.
            let notified = waiter.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let snapshot = match self.store.get_run(run_id).await {
                Ok(snapshot) => snapshot,
                Err(error) => break Err(error),
            };
            if if require_terminal {
                snapshot.state.is_terminal()
            } else {
                snapshot.state.is_wait_target()
            } {
                break Ok(snapshot);
            }

            let remaining = timeout.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                break Ok(snapshot);
            }
            if tokio::time::timeout(remaining, notified).await.is_err() {
                break self.store.get_run(run_id).await;
            }
        };
        self.release_waiter(run_id, waiter).await;
        result
    }

    pub async fn get_run(&self, run_id: &str) -> Result<RunSnapshot> {
        self.store.get_run(run_id).await
    }

    pub async fn get_selected_skills(
        &self,
        run_id: &str,
    ) -> Result<Vec<crate::skill_manager::LoadedSkill>> {
        self.store.get_selected_skills(run_id).await
    }

    pub async fn get_run_detail(&self, run_id: &str, event_limit: i64) -> Result<RunDetail> {
        self.store.get_run_detail(run_id, event_limit).await
    }

    pub async fn list_runs(&self, filter: RunListFilter) -> Result<Vec<RunSnapshot>> {
        self.store.list_runs(filter).await
    }

    pub async fn list_session_runs(
        &self,
        conversation_id: &str,
        limit: i64,
    ) -> Result<Vec<RunSnapshot>> {
        self.store
            .list_runs(RunListFilter {
                conversation_id: Some(conversation_id.to_owned()),
                limit,
                ..RunListFilter::default()
            })
            .await
    }

    #[cfg(test)]
    pub(crate) async fn is_admitted(&self, conversation_id: &str, run_id: &str) -> bool {
        let Some(lane) = self.existing_lane(conversation_id) else {
            return false;
        };
        let lane = lane.lock().await;
        lane.active_run_id.as_deref() == Some(run_id) || lane.queue.iter().any(|id| id == run_id)
    }

    /// True when the in-process runtime still holds a cancellation token or lane slot for `run_id`.
    pub async fn has_live_run(&self, conversation_id: Option<&str>, run_id: &str) -> bool {
        if self
            .run_tokens
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(run_id)
        {
            return true;
        }
        if let Some(conv_id) = conversation_id {
            if let Some(lane) = self.existing_lane(conv_id) {
                let guard = lane.lock().await;
                if guard.active_run_id.as_deref() == Some(run_id)
                    || guard.queue.iter().any(|id| id == run_id)
                {
                    return true;
                }
            }
        }
        false
    }

    async fn waiter_for(&self, run_id: &str) -> Arc<Notify> {
        let mut waiters = self.waiters.lock().await;
        waiters
            .entry(run_id.to_owned())
            .or_insert_with(|| Arc::new(Notify::new()))
            .clone()
    }

    /// Drops the run's entry once its last waiter leaves.
    async fn release_waiter(&self, run_id: &str, waiter: Arc<Notify>) {
        let mut waiters = self.waiters.lock().await;
        // One reference is the map's and one is `waiter`.
        if Arc::strong_count(&waiter) <= 2 {
            waiters.remove(run_id);
        }
    }

    /// How many runs have someone waiting on them.
    #[cfg(test)]
    pub(crate) async fn waiting_runs(&self) -> usize {
        self.waiters.lock().await.len()
    }

    pub(super) async fn notify_run(&self, run_id: &str) {
        if let Some(waiter) = self.waiters.lock().await.get(run_id).cloned() {
            waiter.notify_waiters();
        }
    }

    pub(crate) async fn notify_run_snapshot(&self, snapshot: &RunSnapshot) {
        self.notify_run(&snapshot.id).await;
        if snapshot.state.is_terminal() {
            // A fast peer may already be waiting for this turn to close.
            crate::engine::task_runtime::signal();
        }
        if let Some(conversation_id) = snapshot.conversation_id.as_deref() {
            self.commit_notifier.notify_conversation(conversation_id);
        }
    }
}
