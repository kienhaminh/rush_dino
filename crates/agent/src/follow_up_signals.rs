//! Implicit feedback carried by the user's next message in an operator conversation (ADR 0035):
//! a follow-up that corrects the previous reply is the user's correction; one that does not,
//! after a reply the user saw and did not rate, counts as silent acceptance. Jev judges which;
//! without Jev nothing is recorded, so no acceptance is ever guessed.
use std::sync::Arc;

use rushdino_common::{jev::JevClient, Result};
use sqlx::SqlitePool;

use crate::observations::{
    response_scope, split_quotes, Evidence, NewObservation, ObservationKind, ObservationStore,
    Provenance,
};

const CORRECTION_THRESHOLD: f64 = 0.5;

pub(crate) struct FollowUp {
    pub conversation_id: String,
    pub reply_id: String,
    pub reply_text: String,
    pub user_message_id: String,
    pub user_text: String,
}

/// The last final assistant reply in `conversation_id` when it is an operator conversation
/// (desktop, mobile or private Telegram), where the next message speaks for the user.
pub(crate) async fn previous_reply(
    pool: &SqlitePool,
    conversation_id: &str,
) -> Result<Option<(String, String)>> {
    Ok(sqlx::query_as(
        "SELECT m.id, m.content FROM messages m JOIN conversations c ON c.id=m.conversation_id \
         WHERE m.conversation_id=?1 AND c.kind='user' AND c.source IN ('desktop','mobile','telegram') \
           AND m.role='assistant' AND (m.tool_calls IS NULL OR m.tool_calls IN ('', '[]')) \
         ORDER BY m.created_at DESC, m.rowid DESC LIMIT 1",
    )
    .bind(conversation_id)
    .fetch_optional(pool)
    .await?)
}

/// Judges `follow_up` and appends at most one Observation; failures are logged, never raised.
pub(crate) async fn record(
    pool: Arc<SqlitePool>,
    jev: Option<Arc<JevClient>>,
    follow_up: FollowUp,
) {
    let Some(jev) = jev else {
        tracing::debug!("no Jev; follow-up feedback is not recorded");
        return;
    };
    if let Err(error) = judge(pool, &jev, follow_up).await {
        tracing::warn!(error = %error, "follow-up feedback was not recorded");
    }
}

async fn judge(pool: Arc<SqlitePool>, jev: &JevClient, follow_up: FollowUp) -> Result<()> {
    let chance = jev
        .correction_chance(&follow_up.reply_text, &follow_up.user_text)
        .await?;
    let project_id = response_scope(&pool, &follow_up.conversation_id, &follow_up.reply_id).await?;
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
                    message_id: Some(follow_up.reply_id),
                    user_message_id: Some(follow_up.user_message_id),
                    third_party_quotes: quotes,
                    ..Evidence::default()
                },
            })
            .await?;
        return Ok(());
    }
    let (seen, rated): (bool, bool) = sqlx::query_as(
        "SELECT EXISTS(SELECT 1 FROM output_seen WHERE message_id=?1), \
         EXISTS(SELECT 1 FROM observations WHERE provenance='user' \
           AND json_extract(evidence_json, '$.messageId')=?1)",
    )
    .bind(&follow_up.reply_id)
    .fetch_one(pool.as_ref())
    .await?;
    if !seen || rated {
        return Ok(());
    }
    store
        .append(NewObservation {
            source_id: format!("silent_acceptance:{}", follow_up.reply_id),
            project_id,
            provenance: Provenance::System,
            kind: ObservationKind::Feedback,
            signal: Some("silent_acceptance".to_owned()),
            content: "The user continued without correcting a reply they saw.".to_owned(),
            evidence: Evidence {
                conversation_id: Some(follow_up.conversation_id),
                message_id: Some(follow_up.reply_id),
                user_message_id: Some(follow_up.user_message_id),
                ..Evidence::default()
            },
        })
        .await?;
    Ok(())
}
