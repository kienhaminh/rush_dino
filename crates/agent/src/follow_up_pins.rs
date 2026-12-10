//! Pins an explicit instruction the user gives in their next message in an operator
//! conversation (ADR 0035). Jev judges the follow-up against the reply before it; when it is an
//! instruction for later work, the user's own words are pinned. Without Jev nothing is
//! pinned. Feedback itself is not recorded here:
//! dreams find it in the message log.
use std::sync::Arc;

use chrono::{DateTime, Utc};
use rushdino_common::{models::Message, user_notifications, AppError, Result};
use sqlx::SqlitePool;

use crate::{
    conversation_updates::ConversationCommitNotifier,
    engine::AgentEngine,
    jev::JevClient,
    observations::split_quotes,
    pinned_instructions::{NewPin, PinnedInstructions},
};

const INSTRUCTION_THRESHOLD: f64 = 0.5;

struct FollowUp {
    conversation_id: String,
    run_id: String,
    reply: PreviousReply,
    user_message_id: String,
    user_text: String,
    /// When the user sent it.
    said_at: DateTime<Utc>,
    /// The pinned-instruction delivery budget, which also bounds one pin's text.
    pin_budget: usize,
}

pub(crate) struct PreviousReply {
    pub text: String,
}

impl AgentEngine {
    /// Saves `message` in `conversation_id`; when `speaks_for_user`, `spoken` is then judged
    /// as the follow-up to the reply before it.
    pub(crate) async fn save_user_message_with_follow_up(
        &self,
        conversation_id: &str,
        run_id: &str,
        message: &Message,
        spoken: &str,
        speaks_for_user: bool,
    ) -> Result<()> {
        let reply = if speaks_for_user && self.jev.is_some() {
            Box::pin(previous_reply(self.pool.as_ref(), conversation_id)).await?
        } else {
            None
        };
        if !self
            .conversation
            .save_message_idempotent(conversation_id, message)
            .await?
        {
            return Ok(());
        }
        spawn(
            &self.pool,
            &self.jev,
            self.runtime.commit_notifier(),
            self.config.pinned_instructions_max_chars,
            reply,
            Spoken {
                conversation_id,
                run_id,
                message_id: &message.id,
                text: spoken,
                said_at: message.created_at,
            },
        );
        Ok(())
    }
}

/// A user message saved in an operator conversation, to be judged as a follow-up.
pub(crate) struct Spoken<'a> {
    pub conversation_id: &'a str,
    pub run_id: &'a str,
    pub message_id: &'a str,
    pub text: &'a str,
    /// When the user sent it; a later judgment of an earlier message does not win its key.
    pub said_at: DateTime<Utc>,
}

/// Judges `spoken` in the background as the follow-up to `reply`, read by [`previous_reply`]
/// before the user message was saved.
pub(crate) fn spawn(
    pool: &Arc<SqlitePool>,
    jev: &Option<Arc<JevClient>>,
    commit_notifier: Arc<ConversationCommitNotifier>,
    pin_budget: usize,
    reply: Option<PreviousReply>,
    spoken: Spoken<'_>,
) {
    let (Some(reply), Some(jev)) = (reply, jev.clone()) else {
        return;
    };
    let follow_up = FollowUp {
        conversation_id: spoken.conversation_id.to_owned(),
        run_id: spoken.run_id.to_owned(),
        reply,
        user_message_id: spoken.message_id.to_owned(),
        user_text: spoken.text.to_owned(),
        said_at: spoken.said_at,
        pin_budget,
    };
    let pool = pool.clone();
    tokio::spawn(async move {
        if let Err(error) = pin_instruction(pool, &jev, commit_notifier, follow_up).await {
            tracing::warn!(error = %error, "a follow-up instruction was not pinned");
        }
    });
}

/// The last final assistant reply in `conversation_id` when it is an operator conversation
/// (Main or a general session), where the next message may speak for the user.
pub(crate) async fn previous_reply(
    pool: &SqlitePool,
    conversation_id: &str,
) -> Result<Option<PreviousReply>> {
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT m.id, m.content \
         FROM messages m JOIN conversations c ON c.id=m.conversation_id \
         WHERE m.conversation_id=?1 AND c.kind='user' AND c.source IN ('desktop','session','telegram_dm') \
           AND m.role='assistant' AND (m.tool_calls IS NULL OR m.tool_calls IN ('', '[]')) \
         ORDER BY m.created_at DESC, m.rowid DESC LIMIT 1",
    )
    .bind(conversation_id)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|(_, text)| PreviousReply { text }))
}

/// Pins the user's own words in `follow_up` when Jev judges them an explicit instruction for
/// later work.
async fn pin_instruction(
    pool: Arc<SqlitePool>,
    jev: &JevClient,
    commit_notifier: Arc<ConversationCommitNotifier>,
    follow_up: FollowUp,
) -> Result<()> {
    let chance = jev
        .instruction_chance(&follow_up.reply.text, &follow_up.user_text)
        .await?;
    if chance < INSTRUCTION_THRESHOLD {
        return Ok(());
    }
    let (own, _) = split_quotes(&follow_up.user_text);
    if own.is_empty() {
        return Ok(());
    }
    let store = PinnedInstructions::new(pool.clone(), follow_up.pin_budget);
    let attribute = store.classify_attribute(Some(jev), &own).await;
    persist_pin_or_notify(
        pool.as_ref(),
        &store,
        &commit_notifier,
        &follow_up.conversation_id,
        &follow_up.run_id,
        &follow_up.user_message_id,
        NewPin {
            text: own,
            attribute,
            source_message_id: Some(follow_up.user_message_id.clone()),
            conversation_id: Some(follow_up.conversation_id.clone()),
            instructed_at: Some(follow_up.said_at),
        },
    )
    .await
}

async fn persist_pin_or_notify(
    pool: &SqlitePool,
    store: &PinnedInstructions,
    commit_notifier: &ConversationCommitNotifier,
    conversation_id: &str,
    run_id: &str,
    user_message_id: &str,
    pin: NewPin,
) -> Result<()> {
    let text_chars = pin.text.trim().chars().count();
    let budget = store.budget_chars();
    match store.create(pin).await {
        Ok(_) => {
            let active_len = store.active().await?.len();
            let delivered_len = store.delivered().await?.len();
            if delivered_len < active_len {
                let overflowed = active_len - delivered_len;
                let notice = format!(
                    "Pinned that instruction, but {overflowed} older pinned instruction(s) now sit outside the {budget}-character active pin budget."
                );
                if user_notifications::publish_pin_budget_notice(
                    pool,
                    conversation_id,
                    run_id,
                    user_message_id,
                    &notice,
                )
                .await?
                {
                    commit_notifier.notify_conversation(conversation_id);
                }
            }
            Ok(())
        }
        Err(AppError::Validation(_)) if text_chars > budget => {
            let notice = format!(
                "Could not pin that instruction because it exceeds the {budget}-character pinned-instruction budget ({text_chars} characters)."
            );
            if user_notifications::publish_pin_budget_notice(
                pool,
                conversation_id,
                run_id,
                user_message_id,
                &notice,
            )
            .await?
            {
                commit_notifier.notify_conversation(conversation_id);
            }
            Ok(())
        }
        Err(err) => Err(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    async fn setup_pin_test_db() -> Arc<SqlitePool> {
        Arc::new(rushdino_common::test_db::memory_pool().await.unwrap())
    }

    #[tokio::test]
    async fn notifies_when_detected_pin_exceeds_budget_or_crowds_out_older_pins() {
        let pool = setup_pin_test_db().await;
        let store = PinnedInstructions::new(pool.clone(), 40);
        let notifier = ConversationCommitNotifier::default();
        let mut rx = notifier.subscribe();

        // 1. Over-budget instruction emits a progress notice and stays idempotent per message id.
        persist_pin_or_notify(
            pool.as_ref(),
            &store,
            &notifier,
            "desktop",
            "r1",
            "m-over",
            NewPin {
                text: "Always format every single database query and response table with exhaustive explanations exceeding budget.".into(),
                attribute: "style".into(),
                source_message_id: Some("m-over".into()),
                conversation_id: Some("desktop".into()),
                instructed_at: Some(Utc::now()),
            },
        )
        .await
        .unwrap();
        assert_eq!(rx.recv().await.unwrap().as_deref(), Some("desktop"));
        persist_pin_or_notify(
            pool.as_ref(),
            &store,
            &notifier,
            "desktop",
            "r1",
            "m-over",
            NewPin {
                text: "x".repeat(60),
                attribute: "style".into(),
                source_message_id: Some("m-over".into()),
                conversation_id: Some("desktop".into()),
                instructed_at: Some(Utc::now()),
            },
        )
        .await
        .unwrap();

        // 2. Cumulative overflow: 2 pins of 25 chars each exceed the 40-char budget.
        for (idx, attr) in [("m1", "tone"), ("m2", "format")] {
            persist_pin_or_notify(
                pool.as_ref(),
                &store,
                &notifier,
                "desktop",
                "r1",
                idx,
                NewPin {
                    text: format!("Keep answers short ({idx}!!)"),
                    attribute: attr.into(),
                    source_message_id: Some(idx.into()),
                    conversation_id: Some("desktop".into()),
                    instructed_at: Some(Utc::now()),
                },
            )
            .await
            .unwrap();
        }
        assert_eq!(rx.recv().await.unwrap().as_deref(), Some("desktop"));

        let notices: Vec<String> = sqlx::query_scalar(
            "SELECT text FROM user_notifications WHERE conversation_id='desktop' ORDER BY rowid",
        )
        .fetch_all(pool.as_ref())
        .await
        .unwrap();
        assert_eq!(notices.len(), 2, "{notices:?}");
        assert!(notices[0].contains("exceeds the 40-character"));
        assert!(notices[1].contains("older pinned instruction(s)"));
    }
}
