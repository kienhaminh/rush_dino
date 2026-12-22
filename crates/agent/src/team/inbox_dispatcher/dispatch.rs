use std::collections::HashSet;

use sqlx::Row;

use rushdino_common::Result;

use super::InboxDispatcher;
use crate::agent_message_store::{inbox_conversation_id, AgentMessage};

impl InboxDispatcher {
    pub(super) async fn reconcile_aborted_queues(&self, active: &HashSet<String>) {
        if active.is_empty() {
            return;
        }
        const REASON: &str = "inbox worker stopped during reload or shutdown";
        let pool = self.turn.conversation.pool();
        let interrupted = match self
            .store
            .reconcile_interrupted_queues(REASON, Some(active))
            .await
        {
            Ok(messages) => messages,
            Err(error) => {
                tracing::warn!(%error, "failed to reconcile interrupted inbox queues");
                return;
            }
        };
        let mut by_queue: std::collections::HashMap<String, HashSet<String>> =
            std::collections::HashMap::new();
        for message in interrupted {
            let queue_key: Option<String> = match sqlx::query_scalar(
                "SELECT queue_key FROM agent_messages WHERE id=?1",
            )
            .bind(&message.id)
            .fetch_optional(pool.as_ref())
            .await
            {
                Ok(key) => key,
                Err(error) => {
                    tracing::warn!(message_id = %message.id, %error, "failed to inspect interrupted inbox queue");
                    None
                }
            };
            if let Some(queue_key) = queue_key {
                by_queue
                    .entry(queue_key)
                    .or_default()
                    .insert(message.to_agent.clone());
            }
            if let Some(processes) = self.processes.as_ref() {
                processes
                    .stop_run(
                        &format!("inbox:{}", message.id),
                        crate::background_processes::reason::DELEGATION_ENDED,
                    )
                    .await;
            }
        }
        if let Some(runtime) = self.runtime.as_ref() {
            for (queue_key, agents) in by_queue {
                for to_agent in agents {
                    let conv_id = inbox_conversation_id(&to_agent, &queue_key);
                    let run_ids: Vec<String> = match sqlx::query_scalar(
                        "SELECT id FROM runtime_runs WHERE conversation_id = ?1 \
                         AND state NOT IN ('completed', 'failed', 'aborted')",
                    )
                    .bind(&conv_id)
                    .fetch_all(pool.as_ref())
                    .await
                    {
                        Ok(ids) => ids,
                        Err(error) => {
                            tracing::warn!(%conv_id, %error, "failed to query interrupted inbox runs");
                            continue;
                        }
                    };
                    for run_id in run_ids {
                        let _ = runtime.mark_failed(&run_id, REASON).await;
                        if let Some(processes) = self.processes.as_ref() {
                            processes
                                .stop_run(
                                    &run_id,
                                    crate::background_processes::reason::DELEGATION_ENDED,
                                )
                                .await;
                        }
                    }
                }
            }
        }
        self.message_notify.notify_one();
    }

    pub(super) async fn fail_claimed_messages(&self, queue_key: &str, error: &str) -> Result<()> {
        let messages: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM agent_messages WHERE queue_key=? AND state='processing'",
        )
        .bind(queue_key)
        .fetch_all(self.turn.conversation.pool().as_ref())
        .await?;
        for message in messages {
            let snapshot = self.store.get(&message).await.ok().flatten();
            let blocked = self.fail_message(&message, error).await?;
            self.group_failure(&message, true).await;
            if let Some(msg) = snapshot {
                if !blocked && !self.turn.agent_manager.is_main(&msg.to_agent) {
                    self.notify_of_teammate_failure(&msg.to_agent, &msg, error)
                        .await;
                }
            }
        }
        Ok(())
    }

    /// A group repeats a failed turn of its, or hands on what it left behind. `again` is false
    /// where the same turn would only fail the same way.
    async fn group_failure(&self, message: &str, again: bool) {
        if let Err(error) = crate::groups::rounds::after_failure(&self.store, message, again).await
        {
            tracing::warn!(%message, %error, "could not hand on a failed group turn");
        }
    }

    async fn fail_message(&self, message: &str, error: &str) -> Result<bool> {
        let mut blocked = false;
        if let Ok(Some(msg)) = self.store.get(message).await {
            if let Some(loop_id) = msg.loop_id.as_deref() {
                if let Some(destination) = msg.root_chat_conversation_id.as_deref() {
                    let store = crate::agent_loops::AgentLoopStore::new(
                        self.turn.conversation.pool().clone(),
                    );
                    blocked = !store.origin_chat_available(destination).await?;
                }
                let failure = if blocked {
                    "original chat is unavailable"
                } else {
                    error
                };
                let store =
                    crate::agent_loops::AgentLoopStore::new(self.turn.conversation.pool().clone());
                let _ = store
                    .finish_run_by_message(
                        loop_id,
                        message,
                        if blocked { "blocked" } else { "failed" },
                        None,
                        Some(failure),
                        chrono::Utc::now(),
                    )
                    .await;
            }
        }
        self.store
            .mark_failed(
                message,
                if blocked {
                    "original chat is unavailable"
                } else {
                    error
                },
            )
            .await?;
        Ok(blocked)
    }

    pub(super) async fn pending_agents(&self) -> Result<Vec<String>> {
        let pending = sqlx::query(
            "SELECT DISTINCT queue_key, to_agent FROM agent_messages \
             WHERE state='pending' AND (not_before IS NULL OR not_before <= ?)",
        )
        .bind(chrono::Utc::now().to_rfc3339())
        .fetch_all(self.turn.conversation.pool().as_ref())
        .await?;
        let enabled: HashSet<String> = self
            .turn
            .agent_manager
            .list()
            .into_iter()
            .filter(|agent| agent.inbox_enabled)
            .map(|agent| agent.id)
            .collect();
        let mut queue_keys = pending
            .into_iter()
            .filter_map(|row| {
                let agent_id: String = row.get("to_agent");
                ((self.turn.agent_manager.is_main(&agent_id) && self.has_engine())
                    || enabled.contains(&agent_id))
                .then(|| row.get::<String, _>("queue_key"))
            })
            .collect::<Vec<_>>();
        queue_keys.sort();
        queue_keys.dedup();
        Ok(queue_keys)
    }

    pub(super) async fn process_agent(&self, queue_key: &str) -> Result<()> {
        loop {
            let Some(message) = self.store.claim_next_pending(queue_key).await? else {
                break;
            };
            let agent_id = message.to_agent.clone();
            if message.from_agent == crate::heartbeat::SENDER
                && message.kind == crate::heartbeat::KIND
            {
                if let Err(error) = self.process_follow_up(&message.id).await {
                    // A transient failure saving an outcome must leave this occurrence retryable.
                    self.store
                        .mark_failed(&message.id, &error.to_string())
                        .await?;
                }
                continue;
            }
            if self.turn.agent_manager.is_main(&agent_id) {
                if !self.has_engine() {
                    self.store.requeue(&message.id).await?;
                    break;
                }
                let batch = self.coalesce_main_deliverables(queue_key, message).await;
                if let Err(err) = Box::pin(self.process_main_messages(batch.clone())).await {
                    if !self.has_engine() {
                        break;
                    }
                    let err_text = err.to_string();
                    let tasks =
                        crate::bot_tasks::BotTaskStore::new(self.turn.conversation.pool().clone());
                    for msg in &batch {
                        self.fail_message(&msg.id, &err_text).await?;
                        let _ = tasks
                            .sync_from_message(&msg.id, crate::bot_tasks::BotTaskStatus::InProgress)
                            .await;
                        self.group_failure(&msg.id, crate::run_recovery::can_succeed_later(&err))
                            .await;
                        tracing::warn!(
                            agent = %agent_id,
                            queue_key,
                            message_id = %msg.id,
                            error = %err,
                            "inbox message processing failed"
                        );
                    }
                }
                continue;
            }
            if self
                .safety
                .auto_pause
                .is_paused(crate::safety::ItemKind::Agent, &agent_id)
                .await?
            {
                self.store.requeue(&message.id).await?;
                break;
            }
            let mut processed =
                Box::pin(self.process_message(&agent_id, queue_key, message.clone())).await;
            if let Err(err) = &processed {
                if crate::run_recovery::is_transient_provider_error(err) {
                    tracing::info!(
                        agent = %agent_id,
                        message_id = %message.id,
                        error = %err,
                        "retrying teammate inbox message after transient provider error"
                    );
                    tokio::time::sleep(crate::run_recovery::transient_retry_delay()).await;
                    processed =
                        Box::pin(self.process_message(&agent_id, queue_key, message.clone())).await;
                }
            }
            if let Err(err) = &processed {
                if super::is_operator_cancelled(err) {
                    // Stopped on purpose: not the teammate's failure, nothing for Main to redo.
                    self.fail_message(&message.id, super::OPERATOR_CANCELLED)
                        .await?;
                    let _ =
                        crate::bot_tasks::BotTaskStore::new(self.turn.conversation.pool().clone())
                            .sync_from_message(
                                &message.id,
                                crate::bot_tasks::BotTaskStatus::InProgress,
                            )
                            .await;
                    self.group_failure(&message.id, false).await;
                    tracing::info!(
                        agent = %agent_id,
                        queue_key,
                        message_id = %message.id,
                        "inbox message cancelled by an abort"
                    );
                    continue;
                }
            }
            self.safety
                .record_agent_outcome(&agent_id, &message.id, &processed)
                .await;
            if let Err(err) = processed {
                let err_text = err.to_string();
                let blocked = self.fail_message(&message.id, &err_text).await?;
                let _ = crate::bot_tasks::BotTaskStore::new(self.turn.conversation.pool().clone())
                    .sync_from_message(&message.id, crate::bot_tasks::BotTaskStatus::InProgress)
                    .await;
                self.group_failure(&message.id, crate::run_recovery::can_succeed_later(&err))
                    .await;
                if !blocked {
                    self.notify_of_teammate_failure(
                        &agent_id,
                        &message,
                        &crate::run_recovery::humanize_error_summary(&err),
                    )
                    .await;
                }
                tracing::warn!(
                    agent = %agent_id,
                    queue_key,
                    message_id = %message.id,
                    error = %err,
                    "inbox message processing failed"
                );
            }
        }
        Ok(())
    }

    async fn coalesce_main_deliverables(
        &self,
        queue_key: &str,
        first: AgentMessage,
    ) -> Vec<AgentMessage> {
        let is_coalescible = first.kind == "deliverable"
            && first.loop_id.is_none()
            && first.mission_id.is_some()
            && crate::channel_turn::channel_of_sender(&first.from_agent).is_none()
            && crate::event_triggers::trigger_of_sender(&first.from_agent).is_none();
        if !is_coalescible {
            return vec![first];
        }
        let mission_id = first.mission_id.as_deref().unwrap_or_default().to_owned();
        if self
            .store
            .has_active_siblings_for_mission(&mission_id)
            .await
            .unwrap_or(false)
        {
            for _ in 0..4 {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                if !self
                    .store
                    .has_active_siblings_for_mission(&mission_id)
                    .await
                    .unwrap_or(false)
                {
                    break;
                }
            }
        }
        let mut batch = vec![first];
        if let Ok(extra) = self
            .store
            .claim_pending_mission_deliverables(queue_key, &mission_id)
            .await
        {
            batch.extend(extra);
        }
        batch
    }

    /// Tells whoever gave `agent_id` the failed task (or Main) so it can recover it.
    pub(super) async fn notify_of_teammate_failure(
        &self,
        agent_id: &str,
        message: &AgentMessage,
        error_summary: &str,
    ) {
        let queued = match self.store.blocker_recipient(agent_id, message).await {
            Ok(Some(to)) => {
                let body = crate::run_recovery::build_teammate_blocker_message(
                    agent_id,
                    &message.content,
                    error_summary,
                    self.turn.agent_manager.is_main(&to),
                );
                self.store.queue_blocker(&to, agent_id, message, body).await
            }
            Ok(None) => return,
            Err(error) => Err(error),
        };
        match queued {
            Ok(()) => self.message_notify.notify_one(),
            Err(error) => tracing::warn!(
                agent = %agent_id,
                message_id = %message.id,
                %error,
                "failed to report teammate inbox failure"
            ),
        }
    }
}
