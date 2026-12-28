use std::collections::HashSet;

use chrono::Utc;
use rushdino_common::{
    models::{Message, Role},
    timing, Result,
};

use crate::conversation::ConversationManager;

pub(crate) enum TranscriptPolicy {
    Preserve,
}

pub(crate) struct TurnCompletion<'a> {
    pub notification_run: Option<&'a str>,
    pub board_draft: Option<&'a str>,
    pub run_output: Option<&'a str>,
    pub opening_ids: &'a [String],
    pub messages: &'a [Message],
    pub transcript: TranscriptPolicy,
}

impl ConversationManager {
    pub(crate) async fn complete_turn(
        &self,
        conversation_id: &str,
        turn: TurnCompletion<'_>,
    ) -> Result<Vec<Message>> {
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
        // Commit the private draft with the receipt, before a coordinator can
        // observe a completed source run. A standalone assignment has no handoff.
        // A steered run or multiple coordinators make attribution ambiguous.
        // Check durable state here, even if context compaction removed a steer.
        if let (Some(run), Some(draft)) = (turn.notification_run, turn.board_draft) {
            if !draft.trim().is_empty() {
                sqlx::query(
                    "UPDATE task_handoffs SET draft=?1 WHERE draft IS NULL
                    AND NOT EXISTS (SELECT 1 FROM run_steering WHERE run_id=?2)
                    AND (SELECT count(*) FROM tasks WHERE coordinator_run_id=?2)=1
                    AND task_id IN
                    (SELECT task_id FROM tasks WHERE coordinator_run_id=?2 AND status='waiting'
                     AND revision=task_handoffs.revision)",
                )
                .bind(draft)
                .bind(run)
                .execute(&mut *tx)
                .await?;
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
            mirror_peer_reply(&mut tx, conversation_id, run_id, final_message).await?;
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
        sqlx::query("UPDATE conversations SET updated_at=? WHERE id=?")
            .bind(Utc::now().to_rfc3339())
            .bind(conversation_id)
            .execute(&mut *tx)
            .await?;
        body.finish();
        timing::measure("completion_write", "commit", tx.commit()).await?;
        self.notify_commit(conversation_id);
        Ok(stored)
    }
}

pub(crate) async fn mirror_peer_reply(
    db: &mut sqlx::SqliteConnection,
    conversation_id: &str,
    run_id: &str,
    final_message: &Message,
) -> Result<()> {
    // Desktop still reads the direct-message feed. Mirror the committed answer
    // without creating an inbox wake or a second model turn.
    if let Some(bot) = conversation_id.strip_prefix("desktop-peer:") {
        let request: Option<String> = sqlx::query_scalar(
                    "SELECT id FROM bot_messages WHERE id=? AND to_agent=? AND from_agent='operator' AND root_chat_conversation_id=?")
                    .bind(run_id).bind(bot).bind(conversation_id).fetch_optional(&mut *db).await?;
        if let Some(request) = request {
            crate::agent_message_store::insert_structured(
                db,
                crate::agent_message_store::SendMessageOptions {
                    id: Some(final_message.id.clone()),
                    from: bot.into(),
                    to: crate::team_ops::OPERATOR_ID.into(),
                    content: final_message.content.clone(),
                    rich_content: final_message.rich_content.clone(),
                    state: crate::agent_message_store::AgentMessageState::Processed,
                    kind: Some("deliverable".into()),
                    reply_to_message_id: Some(request),
                    root_run_id: Some(run_id.into()),
                    root_chat_conversation_id: Some(conversation_id.into()),
                    ..Default::default()
                },
            )
            .await?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "completion_tests.rs"]
mod tests;
