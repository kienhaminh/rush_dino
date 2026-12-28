use std::sync::Arc;

use rushdino_common::timing::{self, Stage};

use super::{HeldRun, PendingMainRecovery};
use crate::engine::{AgentEngine, AssistantRunJob, AssistantRunOutput};

impl AgentEngine {
    pub(super) async fn finish_dm_attempt(&self, run_id: &str) {
        if let Err(error)=sqlx::query("UPDATE telegram_dm_replies SET state='failed' WHERE run_id=? AND state='pending'
            AND EXISTS(SELECT 1 FROM runtime_runs r WHERE r.id=telegram_dm_replies.run_id AND r.state='failed')")
            .bind(run_id).execute(self.pool.as_ref()).await {
            tracing::warn!(%error,"could not finalize Telegram reply");
        }
        self.telegram_card_reply_notify().notify_one();
    }

    /// Runs `job` on its own task.
    pub(crate) fn spawn_assistant_run(self: Arc<Self>, job: AssistantRunJob) {
        tokio::spawn(async move { self.execute_assistant_run(job).await });
    }

    pub(crate) async fn execute_assistant_run(self: Arc<Self>, mut job: AssistantRunJob) {
        loop {
            let run_id = job.run_id.clone();
            let session_id = job.session_id.clone();
            let conversation_id = job.conversation_id.clone();
            let user_input = job.user_input.clone();
            let provider_override = job.provider_override.clone();
            let model = job.model.clone();
            let thinking_level_override = job.thinking_level_override.clone();
            let persist_user_message = job.recovery_attempt == 0;
            let (next, pending_recovery) = timing::scope(&run_id, "execution", async {
                let execute = Stage::new("execute", "total");
                let mut pending_recovery: Option<PendingMainRecovery> = None;
                let result = Box::pin(self.execute_assistant_with_runtime(
                    &job.bot_id,
                    &run_id,
                    &session_id,
                    &conversation_id,
                    &user_input,
                    job.origin,
                    provider_override.clone(),
                    &job.provider_name,
                    &model,
                    thinking_level_override.clone(),
                    job.mission_id.clone(),
                    &job.ephemeral_context,
                    true,
                    persist_user_message,
                ))
                .await;
                execute.finish();
                let finalize = Stage::new("finalize", "total");
                let completion_tx = job.completion_tx.take();

                match result {
                    Ok(response) => {
                        match self
                            .runtime
                            .mark_completed(&run_id, &response.content)
                            .await
                        {
                            // A failed finalization (a reset may have deleted the
                            // run) still releases the lane below.
                            Err(err) => {
                                if let Some(bus) = self.live_stream_bus() {
                                    bus.reset(&conversation_id, &run_id);
                                }
                                tracing::error!(run_id = %run_id, error = %err, "failed to finalize completed run");
                                if let Some(tx) = completion_tx {
                                    let _ = tx.send(Err(err.to_string()));
                                }
                            }
                            Ok(snapshot) => {
                                if let Some(bus) = self.live_stream_bus() {
                                    if snapshot.state == crate::runtime::RunState::Completed {
                                        bus.clear_completed(&conversation_id, &run_id);
                                    } else {
                                        bus.reset(&conversation_id, &run_id);
                                    }
                                }
                                if let Some(tx) = completion_tx {
                                    let _ = tx.send(
                                        if snapshot.state == crate::runtime::RunState::Completed {
                                            Ok(AssistantRunOutput { response })
                                        } else {
                                            Err(snapshot
                                                .policy
                                                .reason
                                                .clone()
                                                .unwrap_or_else(|| "run aborted".to_owned()))
                                        },
                                    );
                                }
                            }
                        }
                    }
                    Err(err) => {
                        if let Some(bus) = self.live_stream_bus() {
                            bus.reset(&conversation_id, &run_id);
                        }
                        match self.runtime.mark_failed(&run_id, &err.to_string()).await {
                        Err(persist_err) => {
                            tracing::error!(
                                run_id = %run_id,
                                error = %persist_err,
                                "failed to persist failed run state"
                            );
                            if let Some(tx) = completion_tx {
                                let _ = tx.send(Err(err.to_string()));
                            }
                        }
                        Ok(snapshot) => {
                            let aborted = snapshot.state == crate::runtime::RunState::Aborted
                                || snapshot.abort_requested;
                            let conv_source: Option<String> =
                                sqlx::query_scalar("SELECT source FROM conversations WHERE id = ?")
                                    .bind(&conversation_id)
                                    .fetch_optional(self.pool.as_ref())
                                    .await
                                    .ok()
                                    .flatten();
                            let is_background = snapshot.source.as_deref() == Some("ui_action");
                            match crate::run_recovery::classify_main_failure(
                                &err,
                                aborted,
                                job.recovery_attempt,
                                self.config.auto_recovery,
                                conv_source.as_deref().unwrap_or(""),
                                is_background,
                            ) {
                                crate::run_recovery::RecoveryDecision::WakeMain { kind, summary } => {
                                    pending_recovery = Some(PendingMainRecovery {
                                        kind,
                                        summary,
                                        failed_run_id: run_id.clone(),
                                        session_id: session_id.clone(),
                                        conversation_id: conversation_id.clone(),
                                        original_user_input: user_input.clone(),
                                        provider_override: provider_override.clone(),
                                        provider_name: job.provider_name.clone(),
                                        model: model.clone(),
                                        thinking_level_override: thinking_level_override.clone(),
                                        mission_id: job.mission_id.clone(),
                                        next_attempt: job.recovery_attempt.saturating_add(1),
                                    });
                                }
                                crate::run_recovery::RecoveryDecision::Skip => {}
                            }
                            if let Some(tx) = completion_tx {
                                let message = if snapshot.state == crate::runtime::RunState::Aborted {
                                    snapshot
                                        .policy
                                        .reason
                                        .clone()
                                        .unwrap_or_else(|| "run aborted".to_owned())
                                } else {
                                    snapshot.error.clone().unwrap_or_else(|| err.to_string())
                                };
                                let _ = tx.send(Err(message));
                            }
                        }
                        }
                    }
                }

                finalize.finish();
                let next = timing::measure("lane_release", "total", self.runtime.finish_assistant_run(&run_id)).await;
                (next, pending_recovery)
            }).await;
            if conversation_id.starts_with("telegram-dm:")
                && (pending_recovery.is_none() || !matches!(&next, Ok(None)))
            {
                self.finish_dm_attempt(&run_id).await;
            }
            match next {
                Ok(None) => {
                    if let Some(recovery) = pending_recovery {
                        let engine = self.clone();
                        tokio::spawn(async move {
                            if recovery.kind == crate::run_recovery::RecoveryKind::TransientProvider
                            {
                                tokio::time::sleep(crate::run_recovery::transient_retry_delay())
                                    .await;
                            }
                            engine.wake_main_for_recovery(recovery).await;
                        });
                    }
                    return;
                }
                Ok(Some(next_run_id)) => match self
                    .pending_assistant_runs
                    .next_job(&self.runtime, Some(next_run_id))
                    .await
                {
                    // The engine was rebuilt while this run went on: the next run belongs
                    // to the engine that admitted it.
                    Some(HeldRun {
                        job: next_job,
                        engine: Some(engine),
                    }) if !Arc::ptr_eq(&engine, &self) => {
                        engine.spawn_assistant_run(next_job);
                        return;
                    }
                    Some(held) => job = held.job,
                    None => return,
                },
                Err(err) => {
                    tracing::error!(run_id = %run_id, error = %err, "failed to advance session lane");
                    return;
                }
            }
        }
    }
}
