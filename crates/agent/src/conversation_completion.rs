use std::{collections::HashSet, future::Future};

use chrono::Utc;
use rushdino_common::{
    models::{Message, Role},
    Result,
};

use crate::{
    conversation::ConversationManager,
    epoch::{EpochSnapshot, EpochStore, PromptVariant},
};

pub(crate) enum TranscriptPolicy<'a> {
    Preserve { suppressed_reply: Option<&'a str> },
    Append,
}

pub(crate) struct TurnCompletion<'a> {
    pub opening_ids: &'a [String],
    pub messages: &'a [Message],
    pub transcript: TranscriptPolicy<'a>,
}

impl ConversationManager {
    pub(crate) async fn complete_turn<F>(
        &self,
        conversation_id: &str,
        turn: TurnCompletion<'_>,
        fresh: F,
    ) -> Result<Vec<Message>>
    where
        F: Future<Output = Result<Option<(PromptVariant, EpochSnapshot)>>>,
    {
        let opening: HashSet<&str> = turn.opening_ids.iter().map(String::as_str).collect();
        let summary = turn
            .messages
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, message)| {
                if opening.contains(message.id.as_str()) {
                    return None;
                }
                crate::compaction::summary_of(message).map(|summary| (index, summary))
            });
        let refresh = if summary.is_some() {
            fresh.await?
        } else {
            None
        };
        let synthetic: HashSet<&str> = turn
            .messages
            .iter()
            .enumerate()
            .filter(|(_, message)| crate::compaction::summary_of(message).is_some())
            .flat_map(|(index, _)| {
                turn.messages
                    .iter()
                    .skip(index)
                    .take(2)
                    .map(|message| message.id.as_str())
            })
            .collect();
        let pool = self.pool();
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        let mut stored = Vec::new();
        for message in turn.messages.iter().filter(|message| {
            if message.role == Role::System
                || message.is_ephemeral == Some(true)
                || opening.contains(message.id.as_str())
            {
                return false;
            }
            match &turn.transcript {
                TranscriptPolicy::Preserve { suppressed_reply } => {
                    !(synthetic.contains(message.id.as_str())
                        || (message.role == Role::Assistant
                            && message.tool_calls.is_none()
                            && suppressed_reply
                                .is_some_and(|reply| message.content.trim() == reply)))
                }
                _ => true,
            }
        }) {
            if self
                .insert_message(&mut tx, conversation_id, message, true)
                .await?
            {
                stored.push(message.clone());
            }
        }
        if matches!(turn.transcript, TranscriptPolicy::Preserve { .. }) {
            if let Some((index, summary)) = summary {
                if let Some(start) = turn.messages.iter().skip(index + 2).find(|message| {
                    message.role != Role::System && message.is_ephemeral != Some(true)
                }) {
                    sqlx::query(
                        "UPDATE conversations SET context_start_id=?,context_summary=? WHERE id=?",
                    )
                    .bind(&start.id)
                    .bind(summary)
                    .bind(conversation_id)
                    .execute(&mut *tx)
                    .await?;
                }
            }
        }
        if let Some((variant, snapshot)) = refresh {
            EpochStore::rebind_conversation_on(&mut tx, conversation_id, variant, snapshot).await?;
        }
        sqlx::query("UPDATE conversations SET updated_at=? WHERE id=?")
            .bind(Utc::now().to_rfc3339())
            .bind(conversation_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(stored)
    }
}
