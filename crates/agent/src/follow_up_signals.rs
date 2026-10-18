//! Implicit feedback carried by the user's next message in an operator conversation, whether
//! Main answers it or it goes to a Project (ADR 0035):
//! sending the message that produced the previous reply again (the app's Ask again and Retry)
//! is a retry of that reply; a follow-up that corrects the previous reply is the user's
//! correction; one that does neither, after a reply the user saw and did not rate, counts as
//! silent acceptance. Jev judges corrections; without Jev only retries are recorded, so no
//! acceptance is ever guessed. In a Telegram group only the owner's corrections count.
//! When Jev also judges the follow-up an explicit instruction for later work, the user's own
//! words are pinned in the Project the message was sent to, else the conversation's scope.
use std::sync::Arc;

use rushdino_common::{jev::JevClient, models::Message, Result};
use sqlx::SqlitePool;

use crate::{
    engine::AgentEngine,
    observations::{
        conversation_scope, response_scope, split_quotes, Evidence, NewObservation,
        ObservationKind, ObservationStore, Provenance,
    },
    pinned_instructions::{NewPin, PinnedInstructions},
};

const CORRECTION_THRESHOLD: f64 = 0.5;
const INSTRUCTION_THRESHOLD: f64 = 0.5;

#[derive(Clone)]
struct FollowUp {
    conversation_id: String,
    reply: PreviousReply,
    user_message_id: String,
    user_text: String,
    audience: Audience,
    /// The Project the message was sent to, when it was.
    project: Option<String>,
    /// The pinned-instruction delivery budget, which also bounds one pin's text.
    pin_budget: usize,
}

/// Where the user spoke the follow-up.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Audience {
    /// An operator conversation with the user alone.
    Private,
    /// A Telegram group, where others may be talking: only a correction is recorded.
    Group,
}

#[derive(Clone)]
pub(crate) struct PreviousReply {
    pub id: String,
    pub text: String,
    /// The user message the reply answered.
    pub prompt: Option<String>,
}

impl AgentEngine {
    /// Saves `message` in `conversation_id`; when `follow_up` names where the user spoke it,
    /// `spoken` is then judged as the follow-up to the reply before it.
    pub(crate) async fn save_user_message_with_follow_up(
        &self,
        conversation_id: &str,
        message: &Message,
        spoken: &str,
        follow_up: Option<Audience>,
    ) -> Result<()> {
        let reply = if follow_up.is_some() {
            Box::pin(previous_reply(self.pool.as_ref(), conversation_id)).await?
        } else {
            None
        };
        self.conversation
            .save_message(conversation_id, message)
            .await?;
        if let Some(audience) = follow_up {
            spawn(
                &self.pool,
                &self.jev,
                self.config.pinned_instructions_max_chars,
                reply,
                Spoken {
                    conversation_id,
                    message_id: &message.id,
                    text: spoken,
                    audience,
                    project: None,
                },
            );
        }
        Ok(())
    }
}

/// A user message saved in an operator conversation, to be judged as a follow-up.
pub(crate) struct Spoken<'a> {
    pub conversation_id: &'a str,
    pub message_id: &'a str,
    pub text: &'a str,
    pub audience: Audience,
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
    let Some(reply) = reply else {
        return;
    };
    tokio::spawn(record(
        pool.clone(),
        jev.clone(),
        FollowUp {
            conversation_id: spoken.conversation_id.to_owned(),
            reply,
            user_message_id: spoken.message_id.to_owned(),
            user_text: spoken.text.to_owned(),
            audience: spoken.audience,
            project: spoken.project.map(str::to_owned),
            pin_budget,
        },
    ));
}

/// The last final assistant reply in `conversation_id` when it is an operator conversation
/// (desktop, mobile or Telegram), where the next message may speak for the user. While a
/// Project's acknowledgment is the last reply, its result has not arrived: there is none.
pub(crate) async fn previous_reply(
    pool: &SqlitePool,
    conversation_id: &str,
) -> Result<Option<PreviousReply>> {
    let row: Option<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT m.id, m.content, (SELECT u.content FROM messages u \
           WHERE u.conversation_id=m.conversation_id AND u.role='user' \
             AND (u.created_at < m.created_at OR (u.created_at = m.created_at AND u.rowid < m.rowid)) \
           ORDER BY u.created_at DESC, u.rowid DESC LIMIT 1) \
         FROM messages m JOIN conversations c ON c.id=m.conversation_id \
         WHERE m.conversation_id=?1 AND c.kind='user' AND c.source IN ('desktop','mobile','telegram') \
           AND m.role='assistant' AND (m.tool_calls IS NULL OR m.tool_calls IN ('', '[]')) \
         ORDER BY m.created_at DESC, m.rowid DESC LIMIT 1",
    )
    .bind(conversation_id)
    .fetch_optional(pool)
    .await?;
    Ok(row
        .filter(|(id, ..)| !id.starts_with("project-ack-"))
        .map(|(id, text, prompt)| PreviousReply { id, text, prompt }))
}

/// Judges `follow_up`, appends at most one Observation and pins an explicit instruction;
/// failures are logged, never raised.
async fn record(pool: Arc<SqlitePool>, jev: Option<Arc<JevClient>>, follow_up: FollowUp) {
    let retried = follow_up
        .reply
        .prompt
        .as_deref()
        .is_some_and(|prompt| prompt.trim() == follow_up.user_text.trim());
    let recorded = if retried {
        record_retry(pool, follow_up).await
    } else if let Some(jev) = jev {
        let judged = judge(pool.clone(), &jev, follow_up.clone()).await;
        if let Err(error) = pin_instruction(pool, &jev, follow_up).await {
            tracing::warn!(error = %error, "a follow-up instruction was not pinned");
        }
        judged
    } else {
        tracing::debug!("no Jev; follow-up feedback is not recorded");
        return;
    };
    if let Err(error) = recorded {
        tracing::warn!(error = %error, "follow-up feedback was not recorded");
    }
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
        })
        .await?;
    Ok(())
}

async fn record_retry(pool: Arc<SqlitePool>, follow_up: FollowUp) -> Result<()> {
    let project_id = response_scope(&pool, &follow_up.conversation_id, &follow_up.reply.id).await?;
    ObservationStore::new(pool)
        .append(NewObservation {
            source_id: format!("retry:{}", follow_up.user_message_id),
            project_id,
            provenance: Provenance::System,
            kind: ObservationKind::Feedback,
            signal: Some("retry".to_owned()),
            content: "The user sent the same message again instead of accepting the reply."
                .to_owned(),
            evidence: Evidence {
                conversation_id: Some(follow_up.conversation_id),
                message_id: Some(follow_up.reply.id),
                user_message_id: Some(follow_up.user_message_id),
                ..Evidence::default()
            },
        })
        .await?;
    Ok(())
}

async fn judge(pool: Arc<SqlitePool>, jev: &JevClient, follow_up: FollowUp) -> Result<()> {
    let chance = jev
        .correction_chance(&follow_up.reply.text, &follow_up.user_text)
        .await?;
    let project_id = response_scope(&pool, &follow_up.conversation_id, &follow_up.reply.id).await?;
    let store = ObservationStore::new(pool.clone());
    if chance >= CORRECTION_THRESHOLD {
        let (own, quotes) = split_quotes(&follow_up.user_text);
        if own.is_empty() {
            return Ok(());
        }
        store
            .append(NewObservation {
                source_id: format!("correction:{}", follow_up.user_message_id),
                project_id,
                provenance: Provenance::User,
                kind: ObservationKind::Correction,
                signal: None,
                content: own,
                evidence: Evidence {
                    conversation_id: Some(follow_up.conversation_id),
                    message_id: Some(follow_up.reply.id),
                    user_message_id: Some(follow_up.user_message_id),
                    third_party_quotes: quotes,
                    ..Evidence::default()
                },
            })
            .await?;
        return Ok(());
    }
    if follow_up.audience == Audience::Group {
        return Ok(());
    }
    let (seen, rated): (bool, bool) = sqlx::query_as(
        "SELECT EXISTS(SELECT 1 FROM output_seen WHERE message_id=?1), \
         EXISTS(SELECT 1 FROM observations WHERE provenance='user' \
           AND json_extract(evidence_json, '$.messageId')=?1)",
    )
    .bind(&follow_up.reply.id)
    .fetch_one(pool.as_ref())
    .await?;
    if !seen || rated {
        return Ok(());
    }
    store
        .append(NewObservation {
            source_id: format!("silent_acceptance:{}", follow_up.reply.id),
            project_id,
            provenance: Provenance::System,
            kind: ObservationKind::Feedback,
            signal: Some("silent_acceptance".to_owned()),
            content: "The user continued without correcting a reply they saw.".to_owned(),
            evidence: Evidence {
                conversation_id: Some(follow_up.conversation_id),
                message_id: Some(follow_up.reply.id),
                user_message_id: Some(follow_up.user_message_id),
                ..Evidence::default()
            },
        })
        .await?;
    Ok(())
}
