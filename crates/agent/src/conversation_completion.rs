use std::{collections::HashSet, future::Future};

use chrono::Utc;
use rushdino_common::{
    models::{Message, Role},
    timing, Result,
};

use crate::{
    conversation::ConversationManager,
    epoch::{EpochSnapshot, EpochStore, PromptVariant},
};

pub(crate) enum TranscriptPolicy {
    Preserve,
    Append,
}

pub(crate) struct TurnCompletion<'a> {
    pub notification_run: Option<&'a str>,
    pub run_output: Option<&'a str>,
    pub opening_ids: &'a [String],
    pub messages: &'a [Message],
    pub transcript: TranscriptPolicy,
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
        let mut tx = timing::begin(&pool, "completion_write", true).await?;
        let body = timing::Stage::new("completion_write", "body");
        if let (Some(run), Some(output)) = (turn.notification_run, turn.run_output) {
            use crate::runtime::{
                store::{FieldUpdate, RunPatch, RunStore},
                RunState,
            };
            let snapshot = RunStore::patch_run_on(
                &mut tx,
                run,
                RunPatch {
                    state: Some(RunState::Completed),
                    output_text: FieldUpdate::Set(output.into()),
                    active_tool: FieldUpdate::Clear,
                    set_completed_at: true,
                    event_type: Some("completed".into()),
                    event_message: Some("Run completed successfully.".into()),
                    ..RunPatch::default()
                },
            )
            .await?;
            if snapshot.state != RunState::Completed {
                body.finish();
                timing::measure("completion_write", "commit", tx.commit()).await?;
                return Err(rushdino_common::AppError::Agent(
                    "run aborted before output publication".into(),
                ));
            }
        }
        let mut stored = Vec::new();
        for message in turn.messages.iter().filter(|message| {
            if message.role == Role::System
                || message.is_ephemeral == Some(true)
                || opening.contains(message.id.as_str())
            {
                return false;
            }
            match &turn.transcript {
                TranscriptPolicy::Preserve => !synthetic.contains(message.id.as_str()),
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
        if let (Some(run_id), Some(final_message)) = (
            turn.notification_run,
            stored
                .iter()
                .rev()
                .find(|message| message.role == Role::Assistant && message.tool_calls.is_none()),
        ) {
            rushdino_common::user_notifications::link_progress_final(
                &mut tx,
                conversation_id,
                run_id,
                final_message,
            )
            .await?;
        }
        // A reset during the turn deleted the history the summary describes.
        // The ids go in as one JSON array: a long transcript has more ids
        // than SQLite takes parameters.
        let reset = !turn.opening_ids.is_empty()
            && sqlx::query_scalar::<_, bool>(
                "SELECT NOT EXISTS (SELECT 1 FROM messages WHERE conversation_id=? \
                 AND id IN (SELECT value FROM json_each(?)))",
            )
            .bind(conversation_id)
            .bind(serde_json::json!(turn.opening_ids).to_string())
            .fetch_one(&mut *tx)
            .await?;
        if matches!(turn.transcript, TranscriptPolicy::Preserve) && !reset {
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
        body.finish();
        timing::measure("completion_write", "commit", tx.commit()).await?;
        Ok(stored)
    }
}

#[cfg(test)]
#[path = "conversation_completion_tests.rs"]
mod tests;
