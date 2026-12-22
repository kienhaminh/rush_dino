//! Same-run operator input. The inbox and closing barrier share SQLite's writer lock.
use std::{collections::HashSet, sync::Arc};

use rushdino_common::{
    error::RefusalKind,
    models::{Message, Role},
    AppError, Result,
};
use sqlx::{Row, SqlitePool};

use crate::runtime_context::{OperatorMessage, ToolExecutionContext};

fn conflict(message: &str) -> AppError {
    AppError::Refused {
        kind: RefusalKind::Conflict,
        code: "run_not_steerable",
        message: message.into(),
    }
}

impl crate::engine::AgentEngine {
    pub async fn steer_run(
        &self,
        run_id: &str,
        request_id: &str,
        content: &str,
    ) -> Result<crate::RunSnapshot> {
        admit(&self.conversation, run_id, request_id, content).await?;
        self.runtime.get_run(run_id).await
    }
    /// Admit an operator message whose prompt was enriched by the trusted Space adapter.
    pub async fn steer_run_with_operator_source(
        &self,
        run_id: &str,
        request_id: &str,
        content: &str,
        source: &str,
    ) -> Result<crate::RunSnapshot> {
        admit_with_source(
            &self.conversation,
            run_id,
            request_id,
            content,
            Some(source),
        )
        .await?;
        self.runtime.get_run(run_id).await
    }
}

async fn admit(
    conversation_manager: &crate::conversation::ConversationManager,
    run_id: &str,
    request_id: &str,
    content: &str,
) -> Result<()> {
    admit_with_source(conversation_manager, run_id, request_id, content, None).await
}

async fn admit_with_source(
    conversation_manager: &crate::conversation::ConversationManager,
    run_id: &str,
    request_id: &str,
    content: &str,
    source: Option<&str>,
) -> Result<()> {
    let pool = conversation_manager.pool();
    if source.is_some_and(|text| text.trim().is_empty() || !content.contains(text)) {
        return Err(AppError::Validation(
            "invalid operator message source".into(),
        ));
    }
    if request_id.trim().is_empty() || request_id.len() > 256 || content.trim().is_empty() {
        return Err(AppError::Validation(
            "Steering requires a message and a requestId of at most 256 bytes".into(),
        ));
    }
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let row = sqlx::query("SELECT r.conversation_id,r.trace_id,r.state,r.abort_requested,r.steering_closed FROM runtime_runs r JOIN conversations c ON c.id=r.conversation_id WHERE r.id=? AND r.kind='assistant' AND r.parent_run_id IS NULL AND r.source IS NULL AND c.owner_id='local' AND c.kind='user' AND c.parent_id IS NULL AND c.archived_at IS NULL AND (c.source='session' OR (c.source='desktop' AND c.id='desktop'))")
            .bind(run_id).fetch_optional(&mut *tx).await?
            .ok_or_else(|| conflict("Only an owned writable operator Main run accepts steering"))?;
    let prior: Option<String> = sqlx::query_scalar("SELECT m.content FROM run_steering s JOIN messages m ON m.id=s.message_id WHERE s.run_id=? AND s.request_id=?")
            .bind(run_id).bind(request_id).fetch_optional(&mut *tx).await?;
    if let Some(prior) = prior {
        if prior != content {
            return Err(conflict(
                "requestId was already used with different steering text",
            ));
        }
    } else {
        let state: &str = row.get("state");
        if row.get::<bool, _>("abort_requested")
            || row.get::<bool, _>("steering_closed")
            || !matches!(state, "running" | "awaiting_input" | "awaiting_approval")
        {
            return Err(conflict(
                "This run no longer accepts steering; send a new message instead",
            ));
        }
        let conversation: &str = row.get("conversation_id");
        let message = Message::new(uuid::Uuid::new_v4().to_string(), Role::User, content);
        conversation_manager
            .insert_message(&mut tx, conversation, &message, false)
            .await?;
        if let Some(source) = source {
            sqlx::query("INSERT INTO operator_message_sources(message_id,content) VALUES(?,?)")
                .bind(&message.id)
                .bind(source)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("INSERT INTO run_steering(run_id,request_id,message_id) VALUES (?,?,?)")
            .bind(run_id)
            .bind(request_id)
            .bind(&message.id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO trace_message_links(message_id,trace_id,conversation_id,created_at) SELECT ?,trace_id,conversation_id,? FROM runtime_runs WHERE id=? AND trace_id IS NOT NULL")
                .bind(&message.id).bind(message.created_at.to_rfc3339()).bind(run_id).execute(&mut *tx).await?;
        sqlx::query("UPDATE conversations SET updated_at=? WHERE id=?")
            .bind(message.created_at.to_rfc3339())
            .bind(conversation)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// The run and store of a turn that takes same-run operator messages: Main's own top-level
/// turn. Delegated and teammate turns never do.
pub(crate) fn steerable(context: &ToolExecutionContext) -> Option<(&str, &Arc<SqlitePool>)> {
    if !context.is_main() || context.delegation_depth != 0 {
        return None;
    }
    Some((context.run_id.as_deref()?, context.run_pool.as_ref()?))
}

/// The operator messages of this run not in `seen`, recorded as the turn's operator input.
/// `close` also stops admission when none is pending (see [`boundary`]). Returns nothing for
/// a turn that is not [`steerable`].
pub(crate) async fn take(
    context: &ToolExecutionContext,
    seen: &HashSet<&str>,
    close: bool,
) -> Result<Vec<Message>> {
    let Some((run, pool)) = steerable(context) else {
        return Ok(Vec::new());
    };
    let pending = boundary(pool, run, seen, close).await?;
    if context.turn == crate::caller::Turn::Main {
        if let Some(conversation_id) = &context.conversation_id {
            record_operator_messages(context, pool, conversation_id, &pending).await?;
        }
    }
    Ok(pending)
}

async fn record_operator_messages(
    context: &ToolExecutionContext,
    pool: &SqlitePool,
    conversation_id: &str,
    pending: &[Message],
) -> Result<()> {
    let mut admitted = Vec::new();
    for message in pending {
        let text = match &context.space_binding {
            crate::mission_folders::SpaceBinding::DesktopSpace { .. }
            | crate::mission_folders::SpaceBinding::LegacyPinnedFolder { .. } => {
                sqlx::query_scalar::<_, String>(
                    "SELECT content FROM operator_message_sources WHERE message_id=?",
                )
                .bind(&message.id)
                .fetch_optional(pool)
                .await?
            }
            crate::mission_folders::SpaceBinding::None => Some(message.content.clone()),
        };
        if let Some(text) = text {
            admitted.push(OperatorMessage {
                id: message.id.clone(),
                text,
                conversation_id: conversation_id.to_owned(),
                said_at: message.created_at,
            });
        }
    }
    // Missing raw Space text must not leave an earlier CLI grant active.
    if context.desktop_turn && pending.last().map(|m| &m.id) != admitted.last().map(|m| &m.id) {
        let _ = context.desktop_cli_closed.set(());
    }
    context
        .operator_messages
        .write()
        .map_err(|_| AppError::Agent("operator message context unavailable".into()))?
        .extend(admitted);
    Ok(())
}

/// Re-read durable input, excluding identities already present in the recoverable transcript.
/// Closing admission and the final pending check are one transaction.
pub(crate) async fn boundary(
    pool: &SqlitePool,
    run: &str,
    seen: &HashSet<&str>,
    close: bool,
) -> Result<Vec<Message>> {
    // Only acquire a writer lock (`BEGIN IMMEDIATE`) when we may need to close steering;
    // read-only steering checks run inside a snapshot read transaction without blocking writers.
    let mut tx = if close {
        pool.begin_with("BEGIN IMMEDIATE").await?
    } else {
        pool.begin().await?
    };
    let alive: bool = sqlx::query_scalar("SELECT abort_requested=0 AND state NOT IN ('completed','failed','aborted') FROM runtime_runs WHERE id=?")
        .bind(run).fetch_optional(&mut *tx).await?.unwrap_or(false);
    if !alive {
        let _ = tx.rollback().await;
        return Err(AppError::Agent("run aborted or closed".into()));
    }
    let rows = sqlx::query("SELECT m.id,m.role,m.content,m.tool_calls,m.rich_content,m.rich_content_encoding,m.thinking,m.created_at FROM run_steering s JOIN messages m ON m.id=s.message_id WHERE s.run_id=? ORDER BY s.sequence")
        .bind(run).fetch_all(&mut *tx).await?;
    let mut pending = Vec::new();
    for row in rows {
        let message = crate::conversation_mapper::map_message(row)?;
        if !seen.contains(message.id.as_str()) {
            pending.push(message);
        }
    }
    if close && pending.is_empty() {
        sqlx::query("UPDATE runtime_runs SET steering_closed=1 WHERE id=?")
            .bind(run)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(pending)
}

#[cfg(test)]
#[path = "steering_tests.rs"]
mod tests;
