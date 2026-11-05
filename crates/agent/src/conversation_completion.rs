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
    Preserve {
        suppressed_reply: Option<&'a str>,
    },
    Append,
    PreserveAndQueue {
        suppressed_reply: Option<&'a str>,
        project_id: Option<&'a str>,
        origin_trace_id: &'a str,
    },
}

pub(crate) struct TurnCompletion<'a> {
    pub notification_run: Option<&'a str>,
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
                TranscriptPolicy::Preserve { suppressed_reply }
                | TranscriptPolicy::PreserveAndQueue {
                    suppressed_reply, ..
                } => {
                    !(synthetic.contains(message.id.as_str())
                        || (message.role == Role::Assistant
                            && message.tool_calls.is_none()
                            && suppressed_reply
                                .is_some_and(|reply| message.content.trim() == reply)))
                }
                _ => true,
            }
        }) {
            if let Some(project_run) = message.id.strip_prefix("project-result-") {
                let cancelled: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM project_result_synthesis s JOIN runtime_runs r ON r.id=s.synthesis_run_id WHERE s.project_run_id=? AND r.abort_requested=1 AND r.state='running')")
                    .bind(project_run).fetch_one(&mut *tx).await?;
                if cancelled {
                    return Err(rushdino_common::AppError::Agent(
                        "Main synthesis was cancelled before delivery".into(),
                    ));
                }
            }
            if self
                .insert_message(&mut tx, conversation_id, message, true)
                .await?
            {
                if let Some(project_run) = message.id.strip_prefix("project-result-") {
                    sqlx::query("INSERT OR IGNORE INTO project_result_messages (run_id,conversation_id,message_id,created_at) SELECT project_run_id,conversation_id,?,? FROM project_result_synthesis WHERE project_run_id=? AND conversation_id=?")
                        .bind(&message.id).bind(Utc::now().to_rfc3339()).bind(project_run).bind(conversation_id)
                        .execute(&mut *tx).await?;
                    rushdino_common::user_notifications::record_outcome(&mut tx, &message.id)
                        .await?;
                }
                if let TranscriptPolicy::PreserveAndQueue {
                    project_id,
                    origin_trace_id,
                    ..
                } = &turn.transcript
                {
                    sqlx::query(
                        "INSERT INTO kg_ingestion_queue (message_id, project_id, origin_trace_id) VALUES (?, ?, ?)",
                    )
                    .bind(&message.id)
                    .bind(project_id)
                    .bind(origin_trace_id)
                    .execute(&mut *tx)
                    .await?;
                }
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
                &final_message.id,
                &final_message.content,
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
        if matches!(
            turn.transcript,
            TranscriptPolicy::Preserve { .. } | TranscriptPolicy::PreserveAndQueue { .. }
        ) && !reset
        {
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

#[cfg(test)]
#[path = "conversation_completion_tests.rs"]
mod tests;
