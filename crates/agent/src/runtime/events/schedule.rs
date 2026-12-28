//! Poll durable timers and recovery state without creating a model run for an idle bot.
use super::BotEvents;
use rushdino_common::Result;
impl BotEvents {
    pub(super) async fn tick(&self, last_reconcile: &mut Option<chrono::DateTime<chrono::Utc>>) {
        let now = chrono::Utc::now();
        let pool_arc = self.turn.conversation.pool();
        let pool = pool_arc.as_ref();
        if let Ok(hb_settings) = crate::heartbeat::HeartbeatSettingsStore::new(pool.clone())
            .get()
            .await
        {
            if hb_settings.enabled && hb_settings.self_heal_enabled {
                let interval = chrono::Duration::seconds(
                    hb_settings
                        .reconcile_interval_secs
                        .max(crate::heartbeat::MIN_RECONCILE_INTERVAL_SECS),
                );
                let due = last_reconcile.is_none_or(|prev| now - prev >= interval);
                if due {
                    *last_reconcile = Some(now);
                    if let Some(runtime) = self.runtime.as_deref() {
                        match crate::heartbeat::reconcile_stuck_runs(
                            pool,
                            &self.store,
                            runtime,
                            self.processes.as_deref(),
                            now,
                        )
                        .await
                        {
                            Ok(report) => {
                                for failure in report.failed_messages {
                                    if let Ok(Some(msg)) = self.store.get(&failure.message_id).await
                                    {
                                        self.notify_of_teammate_failure(
                                            &failure.bot_id,
                                            &msg,
                                            &failure.reason,
                                        )
                                        .await;
                                    }
                                }
                            }
                            Err(error) => {
                                tracing::warn!(%error, "runtime watchdog error");
                            }
                        }
                    }
                }
            }
            if hb_settings.enabled {
                let running_bots = self
                    .processes
                    .as_deref()
                    .map(|p| p.running_bot_ids())
                    .unwrap_or_default();
                match crate::heartbeat::sweep_and_enqueue_wakes_with_processes(
                    pool,
                    now,
                    4,
                    &running_bots,
                )
                .await
                {
                    Ok(count) if count > 0 => self.store.notify_pending(),
                    Ok(_) => {}
                    Err(error) => {
                        tracing::warn!(%error, "heartbeat backlog sweep error");
                    }
                }
            }
        }
        if let Err(error) = self.tick_agent_loops().await {
            tracing::warn!(%error, "agent loops heartbeat tick error");
        }
        if let Err(error) =
            crate::safety::flush_due_deferred(pool, &self.turn.conversation, now, false).await
        {
            tracing::warn!(%error, "failed to flush deferred proactive deliveries");
        }
    }
    pub async fn tick_agent_loops(&self) -> Result<usize> {
        let store = crate::agent_loops::AgentLoopStore::new(self.turn.conversation.pool().clone());
        store
            .dispatch_due_with_safety(
                self.turn.agent_manager.as_ref(),
                self.store.as_ref(),
                self.safety.as_ref(),
                self.background.as_ref(),
                chrono::Utc::now(),
            )
            .await
    }
}
