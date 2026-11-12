use std::{
    collections::{HashMap, VecDeque},
    sync::{
        atomic::{AtomicU8, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use sqlx::SqlitePool;
use tokio::sync::{Mutex, Notify};
use uuid::Uuid;

use rushdino_common::Result;

use crate::runtime::{
    store::{FieldUpdate, RunPatch, RunStore},
    RunDetail, RunKind, RunListFilter, RunOriginMetadata, RunPolicySnapshot, RunSnapshot, RunState,
    COMMAND_TASK_SOURCE, PROJECT_SYNTHESIS_SOURCE,
};
use crate::system_broker::InputRequestStatus;

/// Parameters for submitting an assistant run with full origin metadata.
pub struct AssistantRunParams<'a> {
    pub session_id: &'a str,
    pub conversation_id: &'a str,
    pub title: &'a str,
    pub input_text: &'a str,
    pub provider: &'a str,
    pub model: &'a str,
    pub fallback_profile_id: Option<&'a str>,
    pub origin: RunOriginMetadata,
    pub parent_session_id: Option<&'a str>,
    pub parent_run_id: Option<&'a str>,
    pub selected_skills: &'a [crate::skill_manager::LoadedSkill],
}

#[derive(Debug, Clone)]
pub struct RunCounts {
    pub total: usize,
    pub active: usize,
    pub queued: usize,
    pub blocked: usize,
    pub failed: usize,
}

#[derive(Debug, Clone)]
pub struct AbortRunOutcome {
    pub snapshot: RunSnapshot,
    pub removed_from_queue: bool,
}

/// Assistant runs execute one at a time per conversation so concurrent ingress
/// (desktop, channels, mobile) cannot interleave writes to the same history.
#[derive(Debug)]
struct ConversationLane {
    active_run_id: Option<String>,
    queue: VecDeque<String>,
}

impl ConversationLane {
    fn new() -> Self {
        Self {
            active_run_id: None,
            queue: VecDeque::new(),
        }
    }
}

type Lane = Arc<Mutex<ConversationLane>>;

pub struct AgentRuntime {
    store: RunStore,
    /// One lock per lane: work in one conversation never waits on another's database writes.
    /// The map itself is locked only to look a lane up.
    lanes: std::sync::Mutex<HashMap<String, Lane>>,
    context_lanes: std::sync::Mutex<HashMap<String, std::sync::Weak<Mutex<()>>>>,
    waiters: Mutex<HashMap<String, Arc<Notify>>>,
    inbox_notify: Arc<Notify>,
    /// Background Trial runs by Experiment.
    trial_tasks: std::sync::Mutex<HashMap<String, Vec<TrialBatch>>>,
    /// The caller tokens of agents' running shell commands and background processes (ADR 0061).
    caller_tokens: Arc<crate::caller_tokens::CallerTokens>,
    permission_policy: Arc<AtomicU8>,
}

/// One background run of an input's Trials and the signal that stops it.
pub(crate) struct TrialBatch {
    pub task: tokio::task::JoinHandle<()>,
    pub stop: tokio::sync::watch::Sender<Option<&'static str>>,
}

impl AgentRuntime {
    pub fn database_pool(&self) -> Arc<SqlitePool> {
        self.store.pool.clone()
    }

    /// Reads admission evidence without resolving today's run defaults or skills.
    pub async fn lookup_run_command(
        &self,
        logical_owner: &str,
        request_id: &str,
        digest: &str,
    ) -> Result<Option<super::store::RunCommandAdmission>> {
        self.store
            .lookup_run_command(logical_owner, request_id, digest)
            .await
    }

    /// Only a new, durably committed reservation permits calling `start_run`.
    pub async fn reserve_run_command(
        &self,
        logical_owner: &str,
        request_id: &str,
        digest: &str,
    ) -> Result<super::store::RunCommandAdmission> {
        self.store
            .reserve_run_command(logical_owner, request_id, digest)
            .await
    }

    /// Saves only the safe admission projection, never the full Run or credentials.
    pub async fn complete_run_command(
        &self,
        logical_owner: &str,
        request_id: &str,
        digest: &str,
        run_id: &str,
        receipt: &serde_json::Value,
    ) -> Result<()> {
        self.store
            .complete_run_command(logical_owner, request_id, digest, run_id, receipt)
            .await
    }

    pub(crate) fn track_trials(&self, experiment_id: &str, batch: TrialBatch) {
        let mut tasks = self.trial_tasks.lock().unwrap_or_else(|e| e.into_inner());
        let running = tasks.entry(experiment_id.to_owned()).or_default();
        running.retain(|batch| !batch.task.is_finished());
        running.push(batch);
    }

    pub(crate) fn take_trials(&self, experiment_id: &str) -> Vec<TrialBatch> {
        self.trial_tasks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(experiment_id)
            .unwrap_or_default()
    }

    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self {
            store: RunStore::new(pool),
            lanes: std::sync::Mutex::new(HashMap::new()),
            context_lanes: Default::default(),
            waiters: Mutex::new(HashMap::new()),
            inbox_notify: Arc::new(Notify::new()),
            trial_tasks: Default::default(),
            caller_tokens: crate::caller_tokens::CallerTokens::new(),
            permission_policy: Arc::new(AtomicU8::new(0)),
        }
    }

    pub fn caller_tokens(&self) -> &Arc<crate::caller_tokens::CallerTokens> {
        &self.caller_tokens
    }

    pub fn permission_policy_handle(&self) -> Arc<AtomicU8> {
        self.permission_policy.clone()
    }

    pub fn set_permission_policy(&self, policy: rushdino_common::config::PermissionPolicy) {
        use rushdino_common::config::PermissionPolicy;
        let value = match policy {
            PermissionPolicy::Standard => 0,
            PermissionPolicy::AutoReview => 1,
            PermissionPolicy::FullAccess => 2,
        };
        self.permission_policy.store(value, Ordering::Release);
    }

    pub(crate) fn inbox_notify(&self) -> Arc<Notify> {
        self.inbox_notify.clone()
    }

    pub async fn reconcile_incomplete_runs(&self, booted_at: &str) -> Result<()> {
        self.store.reconcile_incomplete_runs(booted_at).await
    }

    /// A runtime over a migrated in-memory database, with its pool.
    #[cfg(test)]
    pub(crate) async fn in_memory() -> (Self, Arc<SqlitePool>) {
        let pool = rushdino_common::test_db::memory_pool()
            .await
            .expect("runtime test database");
        let pool = Arc::new(pool);
        (Self::new(pool.clone()), pool)
    }

    /// Fails the next `count` run reads as a transient database error.
    #[cfg(test)]
    pub(crate) fn fail_next_reads(&self, count: usize) {
        self.store
            .failing_reads
            .store(count, std::sync::atomic::Ordering::SeqCst);
    }

    #[cfg(test)]
    pub async fn submit_assistant_run(
        &self,
        session_id: &str,
        conversation_id: &str,
        title: &str,
        input_text: &str,
        provider: &str,
        model: &str,
    ) -> Result<(RunSnapshot, bool)> {
        self.submit_assistant_run_with_origin(AssistantRunParams {
            session_id,
            conversation_id,
            title,
            input_text,
            provider,
            model,
            fallback_profile_id: None,
            origin: RunOriginMetadata::default(),
            parent_session_id: None,
            parent_run_id: None,
            selected_skills: &[],
        })
        .await
    }

    #[cfg(test)]
    async fn submit_assistant_run_with_origin(
        &self,
        p: AssistantRunParams<'_>,
    ) -> Result<(RunSnapshot, bool)> {
        let run_id = Uuid::new_v4().to_string();
        let conversation_id = p.conversation_id.to_owned();
        let source = p.origin.source.clone();
        self.insert_assistant_run(&run_id, p).await?;
        self.start_admitted_run(&run_id, &conversation_id, source.as_deref())
            .await
    }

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

    /// Enters `run_id` in its lane. `source` is the one its caller inserted
    /// the run with; it decides the run's fate only when the row cannot be
    /// read.
    pub async fn start_admitted_run(
        &self,
        run_id: &str,
        conversation_id: &str,
        source: Option<&str>,
    ) -> Result<(RunSnapshot, bool)> {
        // The run's lane comes from its row; the row is read again under the lane's lock, so
        // a session reset of that conversation never lands between them.
        let first = self.store.get_run(run_id).await;
        let source_lane = match &first {
            Ok(run) => lane_id(run.source.as_deref(), conversation_id, run_id),
            Err(_) => conversation_id.to_owned(),
        };
        let lane = self.lane(&source_lane);
        let mut guard = lane.lock().await;
        let read = match first {
            Ok(_) => self.store.get_run(run_id).await,
            Err(error) => Err(error),
        };
        let run = match read {
            Ok(run) => run,
            Err(error) => {
                // Outside a lane, a run is failed, except a Project synthesis:
                // it stays queued for the next dispatch pass. The failure
                // write does not read the row, which may still be unreadable.
                if source != Some(PROJECT_SYNTHESIS_SOURCE) {
                    match self.store.fail_queued_run(run_id, UNADMITTED_ERROR).await {
                        Ok(true) => self.notify_run(run_id).await,
                        Ok(false) => {}
                        Err(error) => {
                            tracing::warn!(run_id = %run_id, %error, "failed to fail an unread run");
                        }
                    }
                }
                self.retire_if_idle(&source_lane, &lane, &guard);
                return Err(error);
            }
        };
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
                self.retire_if_idle(&source_lane, &lane, &guard);
                if !run.is_project_synthesis() {
                    self.fail_unadmitted(run_id).await;
                }
                return Err(error);
            }
        };
        drop(guard);
        self.notify_run(run_id).await;
        Ok((next, start_now))
    }

    fn context_lane(&self, id: &str) -> Arc<Mutex<()>> {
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

    /// Shared by reusable context owners, including owners outside the assistant queue.
    pub(crate) async fn context_guard(&self, id: &str) -> tokio::sync::OwnedMutexGuard<()> {
        self.context_lane(id).lock_owned().await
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

    pub async fn mark_running(&self, run_id: &str, message: &str) -> Result<RunSnapshot> {
        let snapshot = self
            .store
            .patch_run(
                run_id,
                RunPatch {
                    state: Some(RunState::Running),
                    queue_position: FieldUpdate::Clear,
                    set_started_at: true,
                    event_type: Some("running".to_owned()),
                    event_message: Some(message.to_owned()),
                    ..RunPatch::default()
                },
            )
            .await?;
        self.notify_run(run_id).await;
        Ok(snapshot)
    }

    pub async fn mark_tool_started(
        &self,
        run_id: &str,
        tool_name: &str,
        message: Option<String>,
    ) -> Result<RunSnapshot> {
        let snapshot = self
            .store
            .patch_run(
                run_id,
                RunPatch {
                    active_tool: FieldUpdate::Set(tool_name.to_owned()),
                    event_type: Some("tool_started".to_owned()),
                    event_message: message,
                    event_tool_name: Some(tool_name.to_owned()),
                    ..RunPatch::default()
                },
            )
            .await?;
        self.notify_run(run_id).await;
        Ok(snapshot)
    }

    pub async fn mark_tool_finished(
        &self,
        run_id: &str,
        tool_name: &str,
        is_error: bool,
        message: String,
    ) -> Result<RunSnapshot> {
        let snapshot = self
            .store
            .patch_run(
                run_id,
                RunPatch {
                    active_tool: FieldUpdate::Clear,
                    event_type: Some(if is_error {
                        "tool_failed".to_owned()
                    } else {
                        "tool_finished".to_owned()
                    }),
                    event_message: Some(message),
                    event_tool_name: Some(tool_name.to_owned()),
                    ..RunPatch::default()
                },
            )
            .await?;
        self.notify_run(run_id).await;
        Ok(snapshot)
    }

    pub async fn mark_awaiting_input(&self, run_id: &str, tool_name: &str) -> Result<RunSnapshot> {
        let snapshot = self
            .store
            .patch_run(
                run_id,
                RunPatch {
                    state: Some(RunState::AwaitingInput),
                    active_tool: FieldUpdate::Set(tool_name.to_owned()),
                    event_type: Some("input_requested".to_owned()),
                    event_message: Some(format!(
                        "Run is waiting for user input before `{tool_name}` can continue."
                    )),
                    event_tool_name: Some(tool_name.to_owned()),
                    ..RunPatch::default()
                },
            )
            .await?;
        self.notify_run(run_id).await;
        Ok(snapshot)
    }

    pub async fn record_input_resolution(
        &self,
        run_id: &str,
        status: InputRequestStatus,
    ) -> Result<RunSnapshot> {
        let current = self.store.get_run(run_id).await?;
        let was_aborted = current.abort_requested || current.state == RunState::Aborted;
        let snapshot = self
            .store
            .patch_run(
                run_id,
                RunPatch {
                    state: Some(if was_aborted {
                        RunState::Aborted
                    } else {
                        RunState::Running
                    }),
                    active_tool: if was_aborted {
                        FieldUpdate::Clear
                    } else {
                        FieldUpdate::Keep
                    },
                    set_completed_at: was_aborted,
                    event_type: Some(if was_aborted {
                        "aborted".to_owned()
                    } else {
                        match status {
                            InputRequestStatus::Submitted => "input_submitted".to_owned(),
                            InputRequestStatus::Cancelled => "input_cancelled".to_owned(),
                        }
                    }),
                    event_message: Some(if was_aborted {
                        "Run aborted while input was pending.".to_owned()
                    } else {
                        match status {
                            InputRequestStatus::Submitted => {
                                "User submitted the requested input.".to_owned()
                            }
                            InputRequestStatus::Cancelled => {
                                "User cancelled the requested input.".to_owned()
                            }
                        }
                    }),
                    ..RunPatch::default()
                },
            )
            .await?;
        self.notify_run(run_id).await;
        Ok(snapshot)
    }

    pub async fn set_summary(&self, run_id: &str, summary: &str) -> Result<()> {
        self.store.set_summary(run_id, summary).await
    }

    pub async fn mark_completed(&self, run_id: &str, output_text: &str) -> Result<RunSnapshot> {
        let current = self.store.get_run(run_id).await?;
        let snapshot = self
            .store
            .patch_run(
                run_id,
                RunPatch {
                    state: Some(if current.abort_requested {
                        RunState::Aborted
                    } else {
                        RunState::Completed
                    }),
                    output_text: FieldUpdate::Set(output_text.to_owned()),
                    active_tool: FieldUpdate::Clear,
                    set_completed_at: true,
                    event_type: Some(if current.abort_requested {
                        "aborted".to_owned()
                    } else {
                        "completed".to_owned()
                    }),
                    event_message: Some(if current.abort_requested {
                        "Run output was discarded because an abort was requested.".to_owned()
                    } else {
                        "Run completed successfully.".to_owned()
                    }),
                    ..RunPatch::default()
                },
            )
            .await?;
        self.notify_run(run_id).await;
        Ok(snapshot)
    }

    pub async fn record_output_text(&self, run_id: &str, output_text: &str) -> Result<RunSnapshot> {
        let snapshot = self
            .store
            .patch_run(
                run_id,
                RunPatch {
                    output_text: FieldUpdate::Set(output_text.to_owned()),
                    ..RunPatch::default()
                },
            )
            .await?;
        self.notify_run(run_id).await;
        Ok(snapshot)
    }

    pub async fn mark_failed(&self, run_id: &str, error: &str) -> Result<RunSnapshot> {
        let current = self.store.get_run(run_id).await?;
        let snapshot = self
            .store
            .patch_run(
                run_id,
                RunPatch {
                    state: Some(if current.abort_requested {
                        RunState::Aborted
                    } else {
                        RunState::Failed
                    }),
                    active_tool: FieldUpdate::Clear,
                    error: FieldUpdate::Set(error.to_owned()),
                    set_completed_at: true,
                    event_type: Some(if current.abort_requested {
                        "aborted".to_owned()
                    } else {
                        "failed".to_owned()
                    }),
                    event_message: Some(if current.abort_requested {
                        "Run was aborted before the failing work was committed.".to_owned()
                    } else {
                        error.to_owned()
                    }),
                    ..RunPatch::default()
                },
            )
            .await?;
        self.notify_run(run_id).await;
        Ok(snapshot)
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

        let lane_id = lane_id(current.source.as_deref(), conversation_id, run_id);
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
                let lane_id = lane_id(snapshot.source.as_deref(), conversation_id, run_id);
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
                    "Abort requested. The runtime will stop the run after the active step returns."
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

    /// Hides a run outside the caller's session reach, including its Project binding.
    pub async fn ensure_sees_run(
        &self,
        run_id: &str,
        caller: Option<&crate::caller::Caller>,
    ) -> Result<()> {
        let reach = crate::caller::SessionReach::of(caller);
        if reach.all {
            return Ok(());
        }
        let run = self.get_run(run_id).await?;
        let conversations = crate::conversation::ConversationManager::new(self.database_pool());
        let mut project = None;
        for session in [run.conversation_id, run.session_id].into_iter().flatten() {
            if let Ok(record) = conversations.get_conversation_record(&session).await {
                project = record.conversation.project_id;
                break;
            }
        }
        if reach.admits(project.as_deref()) {
            Ok(())
        } else {
            Err(rushdino_common::AppError::NotFound("run not found".into()))
        }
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

    pub async fn counts(&self) -> Result<RunCounts> {
        let runs = self
            .store
            .list_runs(RunListFilter {
                limit: 500,
                ..RunListFilter::default()
            })
            .await?;
        Ok(RunCounts {
            total: runs.len(),
            active: runs
                .iter()
                .filter(|run| {
                    matches!(
                        run.state,
                        RunState::Running | RunState::AwaitingApproval | RunState::AwaitingInput
                    )
                })
                .count(),
            queued: runs
                .iter()
                .filter(|run| run.state == RunState::Queued)
                .count(),
            blocked: runs
                .iter()
                .filter(|run| run.state == RunState::Blocked)
                .count(),
            failed: runs
                .iter()
                .filter(|run| run.state == RunState::Failed)
                .count(),
        })
    }

    pub(crate) async fn is_admitted(&self, conversation_id: &str, run_id: &str) -> bool {
        let Some(lane) = self.existing_lane(conversation_id) else {
            return false;
        };
        let lane = lane.lock().await;
        lane.active_run_id.as_deref() == Some(run_id) || lane.queue.iter().any(|id| id == run_id)
    }

    async fn advance_lane(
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

    async fn remove_queued_run(&self, conversation_id: &str, run_id: &str) -> Result<bool> {
        let Some(lane) = self.existing_lane(conversation_id) else {
            return Ok(false);
        };
        let mut guard = lane.lock().await;
        let before = guard.queue.len();
        guard.queue.retain(|candidate| candidate != run_id);
        let removed = before != guard.queue.len();
        if removed {
            self.renumber_queue(&guard).await?;
        }
        self.retire_if_idle(conversation_id, &lane, &guard);
        Ok(removed)
    }

    /// Writes queue positions in one transaction; the caller holds the lane's lock.
    async fn renumber_queue(&self, lane: &ConversationLane) -> Result<()> {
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

    fn lane(&self, lane_id: &str) -> Lane {
        self.lanes
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .entry(lane_id.to_owned())
            .or_insert_with(|| Arc::new(Mutex::new(ConversationLane::new())))
            .clone()
    }

    fn existing_lane(&self, lane_id: &str) -> Option<Lane> {
        self.lanes
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(lane_id)
            .cloned()
    }

    fn lane_snapshot(&self) -> Vec<(String, Lane)> {
        self.lanes
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
            .map(|(id, lane)| (id.clone(), lane.clone()))
            .collect()
    }

    /// Drops an idle lane from the map unless someone else is about to use it.
    fn retire_if_idle(&self, lane_id: &str, lane: &Lane, guard: &ConversationLane) {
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

    async fn notify_run(&self, run_id: &str) {
        if let Some(waiter) = self.waiters.lock().await.get(run_id).cloned() {
            waiter.notify_waiters();
        }
    }
}

fn enqueue_run(lane: &mut ConversationLane, run_id: &str) -> (bool, usize) {
    if lane.active_run_id.is_none() {
        lane.active_run_id = Some(run_id.to_owned());
        return (true, 0);
    }
    lane.queue.push_back(run_id.to_owned());
    (false, lane.queue.len())
}

const UNADMITTED_ERROR: &str = "The run could not enter its conversation lane.";

/// The lane a run enters: its own for a command task, else its conversation's.
fn lane_id(source: Option<&str>, conversation_id: &str, run_id: &str) -> String {
    if source == Some(COMMAND_TASK_SOURCE) {
        format!("command-task:{run_id}")
    } else {
        conversation_id.to_owned()
    }
}

fn row_missing(error: &rushdino_common::AppError) -> bool {
    matches!(error, rushdino_common::AppError::Db(error) if matches!(**error, sqlx::Error::RowNotFound))
}

pub use crate::runtime::store::NewRunRecord;

#[cfg(test)]
#[path = "service_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "run_command_admission_tests.rs"]
mod run_command_admission_tests;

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
