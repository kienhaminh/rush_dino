use std::collections::HashSet;

use sqlx::Row;

use rushdino_common::Result;

use super::BotEvents;
use crate::agent_message_store::{inbox_conversation_id, AgentMessage};

/// A wake must use the same transcript during execution and shutdown recovery.
pub(super) fn event_conversation_id(message: &AgentMessage, queue_key: &str) -> String {
    if message.from_agent == crate::heartbeat::SENDER && message.kind == crate::heartbeat::KIND {
        format!("heartbeat:{}", message.to_agent)
    } else if message.loop_id.is_some() {
        format!("routine:{}", message.id)
    } else {
        inbox_conversation_id(&message.to_agent, queue_key)
    }
}

impl BotEvents {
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
        let Some(runtime) = self.runtime.as_ref() else {
            self.message_notify.notify_one();
            return;
        };
        for message in interrupted {
            let row = sqlx::query_as::<_,(String,Option<String>)>(
                "SELECT m.queue_key, p.run_id FROM bot_messages m LEFT JOIN peer_inbox_runs p ON p.message_id=m.id WHERE m.id=?",
            ).bind(&message.id).fetch_one(pool.as_ref()).await;
            let (queue, registered) = match row {
                Ok(row) => row,
                Err(error) => {
                    tracing::warn!(message_id = %message.id, %error, "failed to inspect interrupted inbox queue");
                    continue;
                }
            };
            // Registered peer and group messages identify their precise run. Heartbeats,
            // routines and channel receipts use their own conversation lane.
            let conv_id = event_conversation_id(&message, &queue);
            let runs = sqlx::query_scalar::<_, String>(
                "SELECT id FROM runtime_runs WHERE (id=?1 OR (?1 IS NULL AND conversation_id=?2)) \
                 AND state NOT IN ('completed', 'failed', 'aborted')",
            )
            .bind(registered)
            .bind(&conv_id)
            .fetch_all(pool.as_ref())
            .await;
            let run_ids = match runs {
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
        self.message_notify.notify_one();
    }

    pub(super) async fn fail_claimed_messages(&self, queue_key: &str, error: &str) -> Result<()> {
        let messages: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM bot_messages WHERE queue_key=? AND state='processing'",
        )
        .bind(queue_key)
        .fetch_all(self.turn.conversation.pool().as_ref())
        .await?;
        for message in messages {
            let snapshot = self.store.get(&message).await.ok().flatten();
            if let Some(msg) = snapshot {
                let blocked = self.fail_message(&msg, error).await?;
                if !blocked {
                    self.notify_of_teammate_failure(&msg.to_agent, &msg, error)
                        .await;
                }
            }
        }
        Ok(())
    }

    async fn fail_message(&self, claim: &AgentMessage, error: &str) -> Result<bool> {
        let message = &claim.id;
        if let Some(attempt) = &claim.group_attempt {
            sqlx::query("UPDATE bot_messages SET state='failed',failure_reason=? WHERE id=? AND group_attempt=? AND state='processing'")
                .bind(error).bind(message).bind(attempt).execute(self.store.pool().as_ref()).await?;
            return Ok(true);
        }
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
            "SELECT DISTINCT queue_key, to_agent FROM bot_messages \
             WHERE state='pending' AND (not_before IS NULL OR not_before <= ?)",
        )
        .bind(chrono::Utc::now().to_rfc3339())
        .fetch_all(self.turn.conversation.pool().as_ref())
        .await?;
        let mut queue_keys = pending
            .into_iter()
            .filter_map(|row| {
                let agent_id: String = row.get("to_agent");
                self.turn
                    .agent_manager
                    .get_by_id(&agent_id)
                    .is_some_and(|bot| bot.inbox_enabled)
                    .then(|| row.get::<String, _>("queue_key"))
            })
            .collect::<Vec<_>>();
        queue_keys.sort();
        queue_keys.dedup();
        Ok(queue_keys)
    }

    pub(super) async fn process_agent(&self, queue_key: &str) -> Result<()> {
        loop {
            let Some(mut message) = self.store.claim_next_pending(queue_key).await? else {
                break;
            };
            let agent_id = message.to_agent.clone();
            if message.from_agent == crate::heartbeat::SENDER
                && message.kind == crate::heartbeat::KIND
            {
                if let Err(error) =
                    Box::pin(self.process_message(&agent_id, queue_key, message.clone())).await
                {
                    let _ = crate::heartbeat::record_wake_outcome(
                        self.store.pool().as_ref(),
                        &agent_id,
                        false,
                        chrono::Utc::now(),
                        crate::heartbeat::MIN_ACTED_COOLDOWN_SECS,
                    )
                    .await;
                    self.store
                        .mark_failed(&message.id, &error.to_string())
                        .await?;
                }
                continue;
            }
            if self
                .safety
                .auto_pause
                .is_paused(crate::safety::ItemKind::Agent, &agent_id)
                .await?
            {
                self.store.requeue_claim(&message).await?;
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
                    if let Some(attempt) = &message.group_attempt {
                        let next:Option<String>=sqlx::query_scalar("UPDATE bot_messages SET group_attempt=lower(hex(randomblob(16))) WHERE id=? AND group_attempt=? AND state='processing' RETURNING group_attempt")
                            .bind(&message.id).bind(attempt).fetch_optional(self.store.pool().as_ref()).await?;
                        let Some(next) = next else {
                            continue;
                        };
                        message.group_attempt = Some(next);
                    }
                    processed =
                        Box::pin(self.process_message(&agent_id, queue_key, message.clone())).await;
                }
            }
            if let Err(err) = &processed {
                if super::is_operator_cancelled(err) {
                    // Stopped on purpose: do not count this as a failure.
                    self.fail_message(&message, super::OPERATOR_CANCELLED)
                        .await?;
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
                let blocked = self.fail_message(&message, &err_text).await?;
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

    pub(super) async fn notify_of_teammate_failure(
        &self,
        agent_id: &str,
        message: &AgentMessage,
        error_summary: &str,
    ) {
        let queued = match self.store.blocker_recipient(agent_id, message).await {
            Ok(Some(to)) => {
                let body = format!("Could not answer message {}: {error_summary}", message.id);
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
