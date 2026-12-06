use std::sync::Arc;

use tokio::sync::Mutex;

use rushdino_common::Result;

use super::{AgentRuntime, ConversationLane, Lane};

pub(super) const UNADMITTED_ERROR: &str = "The run could not enter its conversation lane.";

impl AgentRuntime {
    pub(super) fn context_lane(&self, id: &str) -> Arc<Mutex<()>> {
        let mut lanes = self
            .context_lanes
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(lane) = lanes.get(id).and_then(std::sync::Weak::upgrade) {
            return lane;
        }
        lanes.retain(|_, lane| lane.strong_count() > 0);
        let lane = Arc::new(Mutex::new(()));
        lanes.insert(id.to_owned(), Arc::downgrade(&lane));
        lane
    }

    pub(super) async fn advance_lane(
        &self,
        conversation_id: &str,
        completed_run_id: &str,
    ) -> Result<Option<String>> {
        let Some(lane) = self.existing_lane(conversation_id) else {
            return Ok(None);
        };
        let mut guard = lane.lock().await;
        let mut completed_run_id = completed_run_id.to_owned();
        loop {
            if guard.active_run_id.as_deref() == Some(completed_run_id.as_str()) {
                guard.active_run_id = None;
            }
            let next_run = guard.queue.pop_front();
            if let Some(next_run_id) = next_run.clone() {
                guard.active_run_id = Some(next_run_id);
            }

            self.renumber_queue(&guard).await?;

            let Some(next_run_id) = next_run else {
                self.retire_if_idle(conversation_id, &lane, &guard);
                return Ok(None);
            };
            match self
                .mark_running(
                    &next_run_id,
                    "Run dequeued and started after the previous item finished.",
                )
                .await
            {
                Ok(_) => return Ok(Some(next_run_id)),
                // The queued run's row is gone; pass over it.
                Err(error) if row_missing(&error) => completed_run_id = next_run_id,
                Err(error) => return Err(error),
            }
        }
    }

    /// Writes queue positions in one transaction; the caller holds the lane's lock.
    pub(super) async fn renumber_queue(&self, lane: &ConversationLane) -> Result<()> {
        let positions: Vec<(String, i64)> = lane
            .queue
            .iter()
            .enumerate()
            .map(|(index, run_id)| (run_id.clone(), (index + 1) as i64))
            .collect();
        // A run whose row is gone is passed over when its turn comes.
        for run_id in self.store.set_queue_positions(&positions).await? {
            self.notify_run(&run_id).await;
        }
        Ok(())
    }

    pub(super) fn lane(&self, lane_id: &str) -> Lane {
        self.lanes
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .entry(lane_id.to_owned())
            .or_insert_with(|| Arc::new(Mutex::new(ConversationLane::new())))
            .clone()
    }

    pub(crate) async fn lock_lane_owned(
        &self,
        lane_id: &str,
    ) -> tokio::sync::OwnedMutexGuard<ConversationLane> {
        let lane = self.lane(lane_id);
        rushdino_common::timing::measure("lane_admit", "lock", lane.lock_owned()).await
    }

    pub(crate) fn retire_if_idle_owned(
        &self,
        lane_id: &str,
        guard: &tokio::sync::OwnedMutexGuard<ConversationLane>,
    ) {
        self.retire_if_idle(
            lane_id,
            tokio::sync::OwnedMutexGuard::mutex(guard),
            guard,
        );
    }

    pub(super) fn retire_if_idle_by_id(&self, lane_id: &str, guard: &ConversationLane) {
        if guard.active_run_id.is_some() || !guard.queue.is_empty() {
            return;
        }
        let mut lanes = self.lanes.lock().unwrap_or_else(|error| error.into_inner());
        if lanes
            .get(lane_id)
            .is_some_and(|held| Arc::strong_count(held) <= 2)
        {
            lanes.remove(lane_id);
        }
    }

    pub(super) fn existing_lane(&self, lane_id: &str) -> Option<Lane> {
        self.lanes
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(lane_id)
            .cloned()
    }

    pub(super) fn lane_snapshot(&self) -> Vec<(String, Lane)> {
        self.lanes
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
            .map(|(id, lane)| (id.clone(), lane.clone()))
            .collect()
    }

    /// Drops an idle lane from the map unless someone else is about to use it.
    pub(super) fn retire_if_idle(&self, lane_id: &str, lane: &Lane, guard: &ConversationLane) {
        if guard.active_run_id.is_some() || !guard.queue.is_empty() {
            return;
        }
        let mut lanes = self.lanes.lock().unwrap_or_else(|error| error.into_inner());
        // One reference is the map's and one is the caller's; any other is waiting for the lock.
        if lanes
            .get(lane_id)
            .is_some_and(|held| Arc::ptr_eq(held, lane))
            && Arc::strong_count(lane) <= 2
        {
            lanes.remove(lane_id);
        }
    }
}

pub(super) fn enqueue_run(lane: &mut ConversationLane, run_id: &str) -> (bool, usize) {
    if lane.active_run_id.is_none() {
        lane.active_run_id = Some(run_id.to_owned());
        return (true, 0);
    }
    lane.queue.push_back(run_id.to_owned());
    (false, lane.queue.len())
}

pub(super) fn row_missing(error: &rushdino_common::AppError) -> bool {
    matches!(error, rushdino_common::AppError::NotFound(_))
        || matches!(error, rushdino_common::AppError::Db(error) if matches!(**error, sqlx::Error::RowNotFound))
}
