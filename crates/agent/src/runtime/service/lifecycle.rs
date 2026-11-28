use uuid::Uuid;

use rushdino_common::Result;

use crate::runtime::{
    store::{FieldUpdate, NewRunRecord, RunPatch, RunStore},
    RunKind, RunPolicySnapshot, RunSnapshot, RunState,
};

use super::{
    lanes::{enqueue_run, row_missing, UNADMITTED_ERROR},
    AbortRunOutcome, AgentRuntime, AssistantRunParams,
};

impl AgentRuntime {
    /// Writes a queued assistant run; it enters the conversation lane only
    /// through `start_admitted_run`.
    pub async fn insert_assistant_run(
        &self,
        run_id: &str,
        p: AssistantRunParams<'_>,
    ) -> Result<()> {
        self.store
            .insert_run(assistant_record(run_id, p))
            .await
            .map(|_| ())
    }

    /// Writes a queued assistant run on the caller's connection; it enters
    /// the conversation lane only through `start_admitted_run`.
    pub async fn insert_assistant_run_in(
        conn: &mut sqlx::SqliteConnection,
        run_id: &str,
        p: AssistantRunParams<'_>,
    ) -> Result<()> {
        RunStore::insert_run_in(conn, &assistant_record(run_id, p)).await
    }

    /// Enters `run_id` in the lane selected by its persisted source.
    pub async fn start_admitted_run(
        &self,
        run_id: &str,
        conversation_id: &str,
    ) -> Result<(RunSnapshot, bool)> {
        // The run's lane comes from its row; the row is read again under the lane's lock, so
        // a session reset of that conversation never lands between them.
        let first = self.store.get_run(run_id).await;
        let lane = self.lane(conversation_id);
        let mut guard = rushdino_common::timing::measure("lane_admit", "lock", lane.lock()).await;
        let read = match first {
            Ok(_) => self.store.get_run(run_id).await,
            Err(error) => Err(error),
        };
        if let Err(error) = read {
            // The failure write does not read the row, which may still be unreadable.
            match self.store.fail_queued_run(run_id, UNADMITTED_ERROR).await {
                Ok(true) => self.notify_run(run_id).await,
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(run_id = %run_id, %error, "failed to fail an unread run");
                }
            }
            self.retire_if_idle(conversation_id, &lane, &guard);
            return Err(error);
        }
        let (start_now, queue_position) = enqueue_run(&mut guard, run_id);
        let next = if start_now {
            self.mark_running(run_id, "Run entered active execution.")
                .await
        } else {
            self.store
                .patch_run(
                    run_id,
                    RunPatch {
                        queue_position: FieldUpdate::Set(queue_position as i64),
                        event_type: Some("queued".to_owned()),
                        event_message: Some(format!(
                            "Run queued behind {} active item(s) in this conversation.",
                            queue_position.saturating_sub(1)
                        )),
                        ..RunPatch::default()
                    },
                )
                .await
        };
        let next = match next {
            Ok(next) => next,
            Err(error) => {
                // Nothing else moved the lane while its lock was held, so the
                // admission is undone exactly.
                if start_now {
                    guard.active_run_id = None;
                } else {
                    guard.queue.retain(|id| id != run_id);
                }
                self.retire_if_idle(conversation_id, &lane, &guard);
                self.fail_unadmitted(run_id).await;
                return Err(error);
            }
        };
        drop(guard);
        self.notify_run(run_id).await;
        Ok((next, start_now))
    }

    /// Runs a conversation operation while its assistant lane is idle and held.
    /// Turns admitted during the operation wait, then read the resulting context.
    pub(crate) async fn with_idle_conversation_lane<T, F>(
        &self,
        conversation_id: &str,
        operation: F,
    ) -> Result<T>
    where
        F: std::future::Future<Output = Result<T>>,
    {
        let _context = self
            .context_lane(conversation_id)
            .try_lock_owned()
            .map_err(|_| {
                rushdino_common::AppError::Conflict(
                    "The session context is currently in use.".to_owned(),
                )
            })?;
        let lane = self.lane(conversation_id);
        let guard = match lane.try_lock() {
            Ok(guard) => guard,
            Err(_) => {
                return Err(rushdino_common::AppError::Conflict(
                    "The conversation is already being updated; try compaction again shortly."
                        .to_owned(),
                ));
            }
        };
        let live_run = match self.store.has_live_conversation_run(conversation_id).await {
            Ok(live) => live,
            Err(error) => {
                self.retire_if_idle(conversation_id, &lane, &guard);
                return Err(error);
            }
        };
        if guard.active_run_id.is_some() || !guard.queue.is_empty() || live_run {
            self.retire_if_idle(conversation_id, &lane, &guard);
            return Err(rushdino_common::AppError::Conflict(
                "A conversation run is active or queued; try compaction again when it finishes."
                    .to_owned(),
            ));
        }

        let result = operation.await;
        self.retire_if_idle(conversation_id, &lane, &guard);
        result
    }

    async fn fail_unadmitted(&self, run_id: &str) {
        if let Err(error) = self.mark_failed(run_id, UNADMITTED_ERROR).await {
            tracing::debug!(run_id = %run_id, %error, "failed to fail an unadmitted run");
        }
    }

    pub async fn finish_assistant_run(&self, run_id: &str) -> Result<Option<String>> {
        let current = match self.store.get_run(run_id).await {
            Ok(current) => current,
            Err(error) if row_missing(&error) => {
                // A session reset deleted the run as it finished; the lane it
                // holds must still move on.
                let mut lane_id = None;
                for (id, lane) in self.lane_snapshot() {
                    if lane.lock().await.active_run_id.as_deref() == Some(run_id) {
                        lane_id = Some(id);
                        break;
                    }
                }
                let next_run = match lane_id {
                    Some(lane_id) => self.advance_lane(&lane_id, run_id).await?,
                    None => None,
                };
                self.notify_run(run_id).await;
                return Ok(next_run);
            }
            Err(error) => return Err(error),
        };
        let Some(conversation_id) = current.conversation_id.as_deref() else {
            self.notify_run(run_id).await;
            return Ok(None);
        };

        let lane_id = conversation_id.to_owned();
        let next_run = self.advance_lane(&lane_id, run_id).await?;
        self.notify_run(run_id).await;
        Ok(next_run)
    }

    pub async fn abort_run(&self, run_id: &str) -> Result<AbortRunOutcome> {
        let snapshot = self.store.get_run(run_id).await?;
        if snapshot.state.is_terminal() {
            return Ok(AbortRunOutcome {
                snapshot,
                removed_from_queue: false,
            });
        }

        if snapshot.state == RunState::Queued {
            let removed = if let Some(conversation_id) = snapshot.conversation_id.as_deref() {
                let lane_id = conversation_id.to_owned();
                self.remove_queued_run(&lane_id, run_id).await?
            } else {
                false
            };
            let aborted = self
                .store
                .patch_run(
                    run_id,
                    RunPatch {
                        state: Some(RunState::Aborted),
                        abort_requested: Some(true),
                        set_completed_at: true,
                        policy: Some(RunPolicySnapshot {
                            reason: Some("Run aborted before execution started.".to_owned()),
                            ..snapshot.policy.clone()
                        }),
                        event_type: Some("aborted".to_owned()),
                        event_message: Some("Run aborted before execution started.".to_owned()),
                        ..RunPatch::default()
                    },
                )
                .await?;
            self.notify_run(run_id).await;
            return Ok(AbortRunOutcome {
                snapshot: aborted,
                removed_from_queue: removed,
            });
        }

        let patch = if matches!(
            snapshot.state,
            RunState::AwaitingApproval | RunState::AwaitingInput
        ) {
            let waiting_message = if snapshot.state == RunState::AwaitingInput {
                "Run aborted while input was pending.".to_owned()
            } else {
                "Run aborted while approval was pending.".to_owned()
            };
            RunPatch {
                state: Some(RunState::Aborted),
                abort_requested: Some(true),
                active_tool: FieldUpdate::Clear,
                set_completed_at: true,
                policy: Some(RunPolicySnapshot {
                    reason: Some(waiting_message.clone()),
                    ..snapshot.policy.clone()
                }),
                event_type: Some("aborted".to_owned()),
                event_message: Some(waiting_message),
                ..RunPatch::default()
            }
        } else {
            RunPatch {
                abort_requested: Some(true),
                event_type: Some("abort_requested".to_owned()),
                event_message: Some(
                    "Abort requested. In-flight model requests are cancelled; no new steps will start."
                        .to_owned(),
                ),
                ..RunPatch::default()
            }
        };
        let updated = self.store.patch_run(run_id, patch).await?;
        self.notify_run(run_id).await;
        Ok(AbortRunOutcome {
            snapshot: updated,
            removed_from_queue: false,
        })
    }

    /// Deletes the runs a session reset clears and takes them out of the
    /// conversation queue. Returns the ids it took out of the queue: their
    /// held jobs are the caller's to drop. The active run keeps its worker,
    /// which moves the lane on when it ends.
    pub async fn delete_session_runs(&self, conversation_id: &str) -> Result<Vec<String>> {
        let (deleted, dequeued) = {
            let lane = self.lane(conversation_id);
            let mut guard = lane.lock().await;
            let deleted = self
                .store
                .delete_by_conversation_id(conversation_id)
                .await?;
            let mut dequeued = Vec::new();
            guard.queue.retain(|id| {
                let gone = deleted.contains(id);
                if gone {
                    dequeued.push(id.clone());
                }
                !gone
            });
            self.renumber_queue(&guard).await?;
            self.retire_if_idle(conversation_id, &lane, &guard);
            (deleted, dequeued)
        };
        for run_id in &deleted {
            self.notify_run(run_id).await;
        }
        Ok(dequeued)
    }
}

fn assistant_record(run_id: &str, p: AssistantRunParams<'_>) -> NewRunRecord {
    NewRunRecord {
        id: run_id.to_owned(),
        kind: RunKind::Assistant,
        state: RunState::Queued,
        origin: p.origin,
        session_id: Some(p.session_id.to_owned()),
        conversation_id: Some(p.conversation_id.to_owned()),
        title: p.title.to_owned(),
        input_text: Some(p.input_text.to_owned()),
        provider: p.provider.to_owned(),
        model: p.model.to_owned(),
        fallback_profile_id: p.fallback_profile_id.map(ToOwned::to_owned),
        queue_position: None,
        policy: RunPolicySnapshot::default(),
        trace_id: Some(Uuid::new_v4().to_string()),
        parent_session_id: p.parent_session_id.map(ToOwned::to_owned),
        parent_run_id: p.parent_run_id.map(ToOwned::to_owned),
        selected_skills: p.selected_skills.to_vec(),
    }
}
