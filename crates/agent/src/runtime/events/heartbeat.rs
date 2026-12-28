//! Heartbeat delivery policy. The prompt runs through the ordinary bot event path.
use super::BotEvents;
use crate::{
    agent_message_store::AgentMessage,
    heartbeat::{record_wake_outcome, MIN_ACTED_COOLDOWN_SECS},
    safety::{
        deliver_proactive_in, destination_target_in, evaluate_proactive_in, DeliveryDecision,
    },
};
use chrono::Utc;
use rushdino_common::Result;

impl BotEvents {
    pub(super) async fn deliver_heartbeat(
        &self,
        message: &AgentMessage,
        content: &str,
        prev_fingerprint: Option<String>,
    ) -> Result<()> {
        let now = Utc::now();
        let pool = self.turn.conversation.pool();
        let bot_id = message.to_agent.clone();
        let is_main = self.turn.agent_manager.is_main(&bot_id);
        let silent = matches!(content.trim(), "" | "HEARTBEAT_OK");
        let after_snapshot = crate::heartbeat::backlog_snapshot(pool.as_ref(), &bot_id, Utc::now())
            .await
            .ok()
            .flatten();
        let backlog_changed =
            after_snapshot.as_ref().map(|s| s.fingerprint.as_str()) != prev_fingerprint.as_deref();
        let acted = !silent || backlog_changed;
        record_wake_outcome(pool.as_ref(), &bot_id, acted, now, MIN_ACTED_COOLDOWN_SECS).await?;

        if !silent {
            let destination = if is_main {
                "desktop".to_owned()
            } else {
                crate::operator_chat::home_id(&bot_id)
            };
            let policy = self.safety.notifications();
            let notice_body = content.trim().to_owned();
            let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
            if let Some(target) =
                destination_target_in(&mut tx, &destination, Some(&bot_id)).await?
            {
                let decision = evaluate_proactive_in(
                    &mut tx,
                    &policy,
                    &destination,
                    "heartbeat",
                    &bot_id,
                    &bot_id,
                    &notice_body,
                    now,
                )
                .await?;
                if matches!(decision, DeliveryDecision::DeliverNow { .. }) {
                    let msg_id = format!("hb-notice:{}", message.id);
                    deliver_proactive_in(
                        &mut tx,
                        &self.turn.conversation,
                        &target,
                        &destination,
                        &bot_id,
                        &msg_id,
                        &notice_body,
                        None,
                        now,
                        false,
                    )
                    .await?;
                }
            }
            tx.commit().await?;
        }

        self.store.mark_processed(&message.id).await
    }
}
