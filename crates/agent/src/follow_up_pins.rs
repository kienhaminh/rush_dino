//! Pins an explicit instruction the user gives in their next message in an operator
//! conversation, whether Main answers it or it goes to a Project (ADR 0035). Jev judges the
//! follow-up against the reply before it; when it is an instruction for later work, the
//! user's own words are pinned in the Project the message was sent to, else the
//! conversation's scope. Without Jev nothing is pinned. Feedback itself is not recorded here:
//! dreams find it in the message log.
use std::sync::Arc;

use chrono::{DateTime, Utc};
use rushdino_common::{jev::JevClient, models::Message, Result};
use sqlx::SqlitePool;

use crate::{
    engine::AgentEngine,
    observations::{conversation_scope, split_quotes},
    pinned_instructions::{NewPin, PinnedInstructions},
};

const INSTRUCTION_THRESHOLD: f64 = 0.5;

struct FollowUp {
    conversation_id: String,
    reply: PreviousReply,
    user_message_id: String,
    user_text: String,
    /// When the user sent it.
    said_at: DateTime<Utc>,
    /// The Project the message was sent to, when it was.
    project: Option<String>,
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
        message: &Message,
        spoken: &str,
        speaks_for_user: bool,
    ) -> Result<()> {
        let reply = if speaks_for_user && self.jev.is_some() {
            Box::pin(previous_reply(self.pool.as_ref(), conversation_id)).await?
        } else {
            None
        };
        self.conversation
            .save_message(conversation_id, message)
            .await?;
        spawn(
            &self.pool,
            &self.jev,
            self.config.pinned_instructions_max_chars,
            reply,
            Spoken {
                conversation_id,
                message_id: &message.id,
                text: spoken,
                said_at: message.created_at,
                project: None,
            },
        );
        Ok(())
    }
}

/// A user message saved in an operator conversation, to be judged as a follow-up.
pub(crate) struct Spoken<'a> {
    pub conversation_id: &'a str,
    pub message_id: &'a str,
    pub text: &'a str,
    /// When the user sent it; a later judgment of an earlier message does not win its key.
    pub said_at: DateTime<Utc>,
    /// The Project the message was sent to, when it was.
    pub project: Option<&'a str>,
}

/// Judges `spoken` in the background as the follow-up to `reply`, read by [`previous_reply`]
/// before the user message was saved.
pub(crate) fn spawn(
    pool: &Arc<SqlitePool>,
    jev: &Option<Arc<JevClient>>,
    pin_budget: usize,
    reply: Option<PreviousReply>,
    spoken: Spoken<'_>,
) {
    let (Some(reply), Some(jev)) = (reply, jev.clone()) else {
        return;
    };
    let follow_up = FollowUp {
        conversation_id: spoken.conversation_id.to_owned(),
        reply,
        user_message_id: spoken.message_id.to_owned(),
        user_text: spoken.text.to_owned(),
        said_at: spoken.said_at,
        project: spoken.project.map(str::to_owned),
        pin_budget,
    };
    let pool = pool.clone();
    tokio::spawn(async move {
        if let Err(error) = pin_instruction(pool, &jev, follow_up).await {
            tracing::warn!(error = %error, "a follow-up instruction was not pinned");
        }
    });
}

/// The last final assistant reply in `conversation_id` when it is an operator conversation
/// (desktop, mobile or Telegram), where the next message may speak for the user. While a
/// Project's acknowledgment is the last reply, its result has not arrived: there is none.
pub(crate) async fn previous_reply(
    pool: &SqlitePool,
    conversation_id: &str,
) -> Result<Option<PreviousReply>> {
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT m.id, m.content \
         FROM messages m JOIN conversations c ON c.id=m.conversation_id \
         WHERE m.conversation_id=?1 AND c.kind='user' AND c.source IN ('desktop','mobile','telegram') \
           AND m.role='assistant' AND (m.tool_calls IS NULL OR m.tool_calls IN ('', '[]')) \
         ORDER BY m.created_at DESC, m.rowid DESC LIMIT 1",
    )
    .bind(conversation_id)
    .fetch_optional(pool)
    .await?;
    Ok(row
        .filter(|(id, _)| !id.starts_with("project-ack-"))
        .map(|(_, text)| PreviousReply { text }))
}

/// Pins the user's own words in `follow_up` when Jev judges them an explicit instruction for
/// later work, in the Project the message was sent to or else the conversation's scope.
async fn pin_instruction(
    pool: Arc<SqlitePool>,
    jev: &JevClient,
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
    let project_id = match follow_up.project {
        Some(project) => Some(project),
        None => conversation_scope(&pool, &follow_up.conversation_id).await?,
    };
    let store = PinnedInstructions::new(pool, follow_up.pin_budget);
    let attribute = store
        .classify_attribute(Some(jev), project_id.as_deref(), &own)
        .await;
    store
        .create(NewPin {
            project_id,
            text: own,
            attribute,
            source_message_id: Some(follow_up.user_message_id),
            conversation_id: Some(follow_up.conversation_id),
            instructed_at: Some(follow_up.said_at),
        })
        .await?;
    Ok(())
}
