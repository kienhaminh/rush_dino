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
        self.insert_traced_assistant_run(run_id, p, Uuid::new_v4().to_string())
            .await
    }

    /// Inbox turns open their root span before registering the runtime run.
    pub(crate) async fn insert_traced_assistant_run(
        &self,
        run_id: &str,
        p: AssistantRunParams<'_>,
        trace_id: String,
    ) -> Result<()> {
        self.store
            .insert_run(assistant_record(run_id, p, trace_id))
            .await
            .map(|_| ())
    }

    pub(crate) async fn insert_traced_assistant_run_in(
        conn: &mut sqlx::SqliteConnection,
        run_id: &str,
        p: AssistantRunParams<'_>,
        trace_id: String,
    ) -> Result<()> {
        RunStore::insert_run_in(conn, &assistant_record(run_id, p, trace_id)).await
    }

    /// Writes a queued assistant run on the caller's connection; it enters
    /// the conversation lane only through `start_admitted_run`.
    pub async fn insert_assistant_run_in(
        conn: &mut sqlx::SqliteConnection,
        run_id: &str,
        p: AssistantRunParams<'_>,
    ) -> Result<()> {
        Self::insert_traced_assistant_run_in(conn, run_id, p, Uuid::new_v4().to_string()).await
    }

    /// Admits an already-committed queued run into `guard` (the caller must hold the lane lock
    /// and drop `guard` before calling `notify_run_snapshot`).
    pub(crate) async fn enqueue_committed_run_under_guard(
        &self,
        conversation_id: &str,
        run_id: &str,
        guard: &mut super::ConversationLane,
    ) -> Result<(RunSnapshot, bool)> {
        let (start_now, queue_position) = enqueue_run(guard, run_id);
        let next = if start_now {
            self.store
                .patch_run(
                    run_id,
                    RunPatch {
                        state: Some(RunState::Running),
                        queue_position: FieldUpdate::Clear,
                        set_started_at: true,
                        event_type: Some("running".to_owned()),
                        event_message: Some("Run entered active execution.".to_owned()),
                        ..RunPatch::default()
                    },
                )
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
        match next {
            Ok(next) if next.state.is_terminal() => {
                if start_now {
                    guard.active_run_id = None;
                } else {
                    guard.queue.retain(|id| id != run_id);
                }
                self.retire_if_idle_by_id(conversation_id, guard);
                Ok((next, false))
            }
            Ok(next) => Ok((next, start_now)),
            Err(error) => {
                // Nothing else moved the lane while its lock was held, so the
                // admission is undone exactly.
                if start_now {
                    guard.active_run_id = None;
                } else {
                    guard.queue.retain(|id| id != run_id);
                }
                self.retire_if_idle_by_id(conversation_id, guard);
                self.fail_unadmitted(run_id).await;
                Err(error)
            }
        }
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
        let snapshot = match read {
            Ok(snapshot) => snapshot,
            Err(error) => {
                // The failure write does not read the row, which may still be unreadable.
                match self.store.fail_queued_run(run_id, UNADMITTED_ERROR).await {
                    Ok(true) => {
                        self.notify_run(run_id).await;
                        self.commit_notifier.notify_conversation(conversation_id);
                    }
                    Ok(false) => {}
                    Err(error) => {
                        tracing::warn!(run_id = %run_id, %error, "failed to fail an unread run");
                    }
                }
                self.retire_if_idle(conversation_id, &lane, &guard);
                return Err(error);
            }
        };
        if snapshot.state.is_terminal() {
            self.retire_if_idle(conversation_id, &lane, &guard);
            return Ok((snapshot, false));
        }
        let (next, start_now) = self
            .enqueue_committed_run_under_guard(conversation_id, run_id, &mut guard)
            .await?;
        drop(guard);
        self.notify_run_snapshot(&next).await;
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
        self.commit_notifier.notify_conversation(conversation_id);
        Ok(next_run)
    }

    /// Returns the in-process cancellation token for `run_id`, linked to its parent run's
    /// token (when present) and pre-cancelled if the run or any ancestor is already aborted.
    pub(crate) async fn cancellation_token(
        &self,
        run_id: &str,
    ) -> tokio_util::sync::CancellationToken {
        if let Some(existing) = self
            .run_tokens
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(run_id)
            .cloned()
        {
            return existing;
        }
        #[derive(sqlx::FromRow)]
        struct OwnerRow {
            id: String,
            state: String,
            abort_requested: i64,
        }
        let chain: Vec<OwnerRow> = sqlx::query_as(
            "WITH RECURSIVE owners(id,parent_run_id,state,abort_requested,depth) AS (\
               SELECT id,parent_run_id,state,abort_requested,0 FROM runtime_runs WHERE id=?1 \
               UNION ALL \
               SELECT r.id,r.parent_run_id,r.state,r.abort_requested,o.depth+1 \
               FROM runtime_runs r JOIN owners o ON r.id=o.parent_run_id\
             ) \
             SELECT id,state,abort_requested FROM owners ORDER BY depth DESC",
        )
        .bind(run_id)
        .fetch_all(self.store.pool.as_ref())
        .await
        .unwrap_or_default();

        let mut tokens = self.run_tokens.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = tokens.get(run_id) {
            return existing.clone();
        }
        if chain.is_empty() {
            let cancelled = tokio_util::sync::CancellationToken::new();
            cancelled.cancel();
            return cancelled;
        }
        let mut parent_token: Option<tokio_util::sync::CancellationToken> = None;
        let last_idx = chain.len() - 1;
        for (idx, owner) in chain.iter().enumerate() {
            let is_target = idx == last_idx;
            let token = if let Some(existing) = tokens.get(&owner.id) {
                existing.clone()
            } else {
                let created = match &parent_token {
                    Some(parent) => parent.child_token(),
                    None => tokio_util::sync::CancellationToken::new(),
                };
                if owner.abort_requested == 0
                    && !matches!(owner.state.as_str(), "completed" | "failed" | "aborted")
                {
                    tokens.insert(owner.id.clone(), created.clone());
                }
                created
            };
            let stopped = owner.abort_requested != 0
                || owner.state == "aborted"
                || (is_target && matches!(owner.state.as_str(), "completed" | "failed"));
            if stopped {
                token.cancel();
            }
            parent_token = Some(token);
        }
        parent_token.unwrap_or_default()
    }

    pub(super) fn retire_run_token(&self, run_id: &str, cancel: bool) {
        if let Some(token) = self
            .run_tokens
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(run_id)
        {
            if cancel {
                token.cancel();
            }
        }
    }

    async fn cancel_run_tree(&self, run_id: &str, remove_root: bool) {
        let ids: Vec<String> = sqlx::query_scalar(
            "WITH RECURSIVE children(id) AS (\
               SELECT id FROM runtime_runs WHERE id=?1 \
               UNION ALL \
               SELECT r.id FROM runtime_runs r JOIN children c ON r.parent_run_id=c.id\
             ) \
             SELECT id FROM children",
        )
        .bind(run_id)
        .fetch_all(self.store.pool.as_ref())
        .await
        .unwrap_or_else(|_| vec![run_id.to_owned()]);
        let mut tokens = self.run_tokens.lock().unwrap_or_else(|e| e.into_inner());
        for id in &ids {
            if let Some(token) = tokens.get(id) {
                token.cancel();
            }
        }
        if let Some(token) = tokens.get(run_id) {
            token.cancel();
        }
        if remove_root {
            tokens.remove(run_id);
        }
    }

    pub async fn abort_run(&self, run_id: &str) -> Result<AbortRunOutcome> {
        let initial = self.store.get_run(run_id).await?;
        if initial.state.is_terminal() {
            return Ok(AbortRunOutcome {
                snapshot: initial,
                removed_from_queue: false,
            });
        }

        let (snapshot, removed_from_queue) =
            if let Some(conversation_id) = initial.conversation_id.clone() {
                let lane = self.lane(&conversation_id);
                let mut guard = lane.lock().await;
                let snapshot = self.store.get_run(run_id).await?;
                if snapshot.state.is_terminal() {
                    self.retire_if_idle(&conversation_id, &lane, &guard);
                    return Ok(AbortRunOutcome {
                        snapshot,
                        removed_from_queue: false,
                    });
                }
                let result = self
                    .abort_run_locked(Some((&conversation_id, &mut guard)), snapshot)
                    .await;
                self.retire_if_idle(&conversation_id, &lane, &guard);
                result?
            } else {
                self.abort_run_locked(None, initial).await?
            };

        self.notify_run_snapshot(&snapshot).await;
        if removed_from_queue {
            if let Some(conversation_id) = snapshot.conversation_id.as_deref() {
                self.commit_notifier.notify_conversation(conversation_id);
            }
        }
        self.cancel_run_tree(run_id, snapshot.state.is_terminal())
            .await;
        Ok(AbortRunOutcome {
            snapshot,
            removed_from_queue,
        })
    }

    async fn abort_run_locked(
        &self,
        lane: Option<(&str, &mut super::ConversationLane)>,
        snapshot: RunSnapshot,
    ) -> Result<(RunSnapshot, bool)> {
        if snapshot.state == RunState::Queued {
            let removed = if let Some((_, guard)) = lane {
                let before = guard.queue.len();
                guard.queue.retain(|candidate| candidate != &snapshot.id);
                let removed = before != guard.queue.len();
                if removed {
                    self.renumber_queue(guard).await?;
                }
                removed
            } else {
                false
            };
            let aborted = self
                .store
                .patch_run(
                    &snapshot.id,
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
            return Ok((aborted, removed));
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
        let updated = self.store.patch_run(&snapshot.id, patch).await?;
        Ok((updated, false))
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
            self.retire_run_token(run_id, true);
            self.notify_run(run_id).await;
        }
        if !deleted.is_empty() {
            self.commit_notifier.notify_conversation(conversation_id);
        }
        Ok(dequeued)
    }
}

fn assistant_record(run_id: &str, p: AssistantRunParams<'_>, trace_id: String) -> NewRunRecord {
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
        trace_id: Some(trace_id),
        parent_session_id: p.parent_session_id.map(ToOwned::to_owned),
        parent_run_id: p.parent_run_id.map(ToOwned::to_owned),
        selected_skills: p.selected_skills.to_vec(),
    }
}
