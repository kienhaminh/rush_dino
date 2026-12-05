use std::collections::HashSet;

use sqlx::Row;

use rushdino_common::Result;

use super::InboxDispatcher;
use crate::{
    agent_message_store::{inbox_conversation_id, AgentMessage, AgentMessageState, SendMessageOptions},
    team_inbox::MAX_MISSION_HOPS,
};

impl InboxDispatcher {
    pub(super) async fn reconcile_aborted_queues(&self, active: &HashSet<String>) {
        if active.is_empty() {
            return;
        }
        const REASON: &str = "inbox worker stopped during reload or shutdown";
        let pool = self.turn.conversation.pool();
        for queue_key in active {
            let rows = match sqlx::query(
                "SELECT id, to_agent, loop_id FROM agent_messages WHERE queue_key = ?1 AND state = 'processing'",
            )
            .bind(queue_key)
            .fetch_all(pool.as_ref())
            .await
            {
                Ok(rows) => rows,
                Err(error) => {
                    tracing::warn!(%queue_key, %error, "failed to inspect interrupted inbox queue");
                    continue;
                }
            };
            let mut to_agents = HashSet::new();
            for row in rows {
                let id: String = row.get("id");
                let to_agent: String = row.get("to_agent");
                let loop_id: Option<String> = row.get("loop_id");
                if let Err(error) = self.store.mark_failed(&id, REASON).await {
                    tracing::warn!(%queue_key, message_id = %id, %error, "failed to mark interrupted inbox message failed");
                    continue;
                }
                self.store
                    .sync_failed_dependents(&id, loop_id.as_deref(), REASON)
                    .await;
                if let Some(processes) = self.processes.as_ref() {
                    let fallback_run_id = format!("inbox:{id}");
                    processes
                        .stop_run(
                            &fallback_run_id,
                            crate::background_processes::reason::DELEGATION_ENDED,
                        )
                        .await;
                }
                to_agents.insert(to_agent);
            }
            if let Some(runtime) = self.runtime.as_ref() {
                for to_agent in to_agents {
                    let conv_id = inbox_conversation_id(&to_agent, queue_key);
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
            self.fail_message(&message, error).await?;
            if let Some(msg) = snapshot {
                if msg.to_agent != crate::agent_manager::MAIN_BOT_ID {
                    self.notify_main_of_teammate_failure(&msg.to_agent, &msg, error)
                        .await;
                }
            }
        }
        Ok(())
    }

    async fn fail_message(&self, message: &str, error: &str) -> Result<()> {
        if let Ok(Some(msg)) = self.store.get(message).await {
            if let Some(loop_id) = msg.loop_id.as_deref() {
                let store =
                    crate::agent_loops::AgentLoopStore::new(self.turn.conversation.pool().clone());
                let _ = store
                    .finish_run_by_message(
                        loop_id,
                        message,
                        "failed",
                        None,
                        Some(error),
                        chrono::Utc::now(),
                    )
                    .await;
            }
        }
        self.store.mark_failed(message, error).await?;
        Ok(())
    }

    pub(super) async fn pending_agents(&self) -> Result<Vec<String>> {
        let pending = sqlx::query(
            "SELECT DISTINCT queue_key, to_agent FROM agent_messages WHERE state='pending'",
        )
        .fetch_all(self.turn.conversation.pool().as_ref())
        .await?;
        let enabled: HashSet<String> = self
            .turn
            .agent_manager
            .list()
            .into_iter()
            .filter(|agent| agent.inbox_enabled)
            .map(|agent| agent.name)
            .collect();
        let mut queue_keys = pending
            .into_iter()
            .filter_map(|row| {
                let agent_id: String = row.get("to_agent");
                ((agent_id == "main" && self.has_engine()) || enabled.contains(&agent_id))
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
            if agent_id == crate::agent_manager::MAIN_BOT_ID {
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
                            .sync_from_message(&msg.id, crate::bot_tasks::BotTaskStatus::Blocked)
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
                    processed = Box::pin(self.process_message(
                        &agent_id,
                        queue_key,
                        message.clone(),
                    ))
                    .await;
                }
            }
            if let Err(err) = &processed {
                if super::is_operator_cancelled(err) {
                    // Stopped on purpose: not the teammate's failure, nothing for Main to redo.
                    self.fail_message(&message.id, super::OPERATOR_CANCELLED)
                        .await?;
                    let _ = crate::bot_tasks::BotTaskStore::new(
                        self.turn.conversation.pool().clone(),
                    )
                    .sync_from_message(&message.id, crate::bot_tasks::BotTaskStatus::Blocked)
                    .await;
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
                self.fail_message(&message.id, &err_text).await?;
                let _ = crate::bot_tasks::BotTaskStore::new(self.turn.conversation.pool().clone())
                    .sync_from_message(&message.id, crate::bot_tasks::BotTaskStatus::Blocked)
                    .await;
                self.notify_main_of_teammate_failure(
                    &agent_id,
                    &message,
                    &crate::run_recovery::humanize_error_summary(&err),
                )
                .await;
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

    async fn notify_main_of_teammate_failure(
        &self,
        agent_id: &str,
        message: &AgentMessage,
        error_summary: &str,
    ) {
        if agent_id == crate::agent_manager::MAIN_BOT_ID
            || message.hop_count >= MAX_MISSION_HOPS
            || (message.from_agent != crate::agent_manager::MAIN_BOT_ID
                && message.root_chat_conversation_id.is_none())
        {
            return;
        }
        let body = crate::run_recovery::build_teammate_blocker_message(
            agent_id,
            &message.content,
            error_summary,
        );
        let options = SendMessageOptions {
            from: agent_id.to_owned(),
            to: crate::agent_manager::MAIN_BOT_ID.to_owned(),
            content: body,
            state: AgentMessageState::Pending,
            kind: Some("blocker".to_owned()),
            root_chat_conversation_id: message
                .root_chat_conversation_id
                .clone()
                .or_else(|| Some(rushdino_common::models::DESKTOP_CONVERSATION_ID.to_owned())),
            root_run_id: message.root_run_id.clone(),
            mission_id: message.mission_id.clone(),
            hop_count: Some(message.hop_count.saturating_add(1)),
            ..Default::default()
        };
        match self.store.send_structured(options).await {
            Ok(_) => self.message_notify.notify_one(),
            Err(error) => tracing::warn!(
                agent = %agent_id,
                message_id = %message.id,
                %error,
                "failed to notify main of teammate inbox failure"
            ),
        }
    }
}
