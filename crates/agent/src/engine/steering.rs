//! Same-run operator input, and in a group what teammates say to the bot. The inbox and closing
//! barrier share SQLite's writer lock.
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
    /// Shared authorization and closing barrier for steering and direct question replies.
    pub async fn operator_steering_target(
        connection: &mut sqlx::SqliteConnection,
        run_id: &str,
    ) -> Result<OperatorSteeringTarget> {
        let row = sqlx::query("SELECT r.conversation_id,r.trace_id,r.state,r.abort_requested,r.steering_closed FROM runtime_runs r JOIN conversations c ON c.id=r.conversation_id WHERE r.id=? AND r.kind='assistant' AND r.parent_run_id IS NULL AND r.source IS NULL AND c.owner_id='local' AND c.kind='user' AND c.parent_id IS NULL AND c.archived_at IS NULL AND (c.source='session' OR (c.source='desktop' AND c.id='desktop') OR (c.source='desktop_peer' AND EXISTS(SELECT 1 FROM bots b WHERE c.id='desktop-peer:' || b.id)))")
            .bind(run_id).fetch_optional(&mut *connection).await?
            .ok_or_else(|| conflict("Only an owned writable operator run accepts steering"))?;
        Ok(OperatorSteeringTarget(row))
    }

    pub async fn steer_run(
        &self,
        run_id: &str,
        request_id: &str,
        content: &str,
    ) -> Result<crate::RunSnapshot> {
        admit(&self.conversation, run_id, request_id, content).await?;
        self.runtime.get_run(run_id).await
    }
}

pub struct OperatorSteeringTarget(sqlx::sqlite::SqliteRow);

impl OperatorSteeringTarget {
    pub fn writable_conversation(&self) -> Result<&str> {
        let row = &self.0;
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
        Ok(conversation)
    }
}

async fn admit(
    conversation_manager: &crate::conversation::ConversationManager,
    run_id: &str,
    request_id: &str,
    content: &str,
) -> Result<()> {
    let pool = conversation_manager.pool();
    if request_id.trim().is_empty() || request_id.len() > 256 || content.trim().is_empty() {
        return Err(AppError::Validation(
            "Steering requires a message and a requestId of at most 256 bytes".into(),
        ));
    }
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let target = crate::AgentEngine::operator_steering_target(&mut tx, run_id).await?;
    let prior: Option<String> = sqlx::query_scalar("SELECT m.content FROM run_steering s JOIN messages m ON m.id=s.message_id WHERE s.run_id=? AND s.request_id=?")
            .bind(run_id).bind(request_id).fetch_optional(&mut *tx).await?;
    if let Some(prior) = prior {
        if prior != content {
            return Err(conflict(
                "requestId was already used with different steering text",
            ));
        }
    } else {
        let conversation = target.writable_conversation()?;
        let message = Message::new(uuid::Uuid::new_v4().to_string(), Role::User, content);
        conversation_manager
            .insert_message(&mut tx, conversation, &message, false)
            .await?;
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

/// Top-level operator conversations and group turns accept same-run input.
pub(crate) fn steerable(context: &ToolExecutionContext) -> Option<(&str, &Arc<SqlitePool>)> {
    if !(context.turn == crate::caller::TurnAuthority::Operator || group_turn(context).is_some())
        || context.delegation_depth != 0
    {
        return None;
    }
    Some((context.run_id.as_deref()?, context.run_pool.as_ref()?))
}

fn group_turn(context: &ToolExecutionContext) -> Option<&str> {
    context
        .conversation_id
        .as_deref()
        .filter(|id| crate::groups::wakes::group_of_conversation(id).is_some())
}

/// The messages sent to this run that are not in `seen`; the operator's are recorded as the
/// turn's operator input. `close` also stops admission when none is pending (see
/// [`boundary`]). Returns nothing for a turn that is not [`steerable`].
pub(crate) async fn take(
    context: &ToolExecutionContext,
    seen: &HashSet<&str>,
    close: bool,
) -> Result<Vec<Message>> {
    let Some((run, pool)) = steerable(context) else {
        return Ok(Vec::new());
    };
    let pending = boundary(pool, run, seen, close).await?;
    if let Some(conversation) = group_turn(context) {
        // Only the operator's posts are taken in, as they wrote them.
        add_operator_messages(context, conversation, &pending)?;
    } else if context.turn == crate::caller::TurnAuthority::Operator {
        if let Some(conversation_id) = &context.conversation_id {
            record_operator_messages(context, conversation_id, &pending)?;
        }
    }
    Ok(pending)
}

fn record_operator_messages(
    context: &ToolExecutionContext,
    conversation_id: &str,
    pending: &[Message],
) -> Result<()> {
    if context.is_workspace_fenced() {
        // Words that are not taken as the operator's must not leave an earlier CLI grant active.
        if context.desktop_turn && !pending.is_empty() {
            let _ = context.desktop_cli_closed.set(());
        }
        return Ok(());
    }
    add_operator_messages(context, conversation_id, pending)
}

fn add_operator_messages(
    context: &ToolExecutionContext,
    conversation_id: &str,
    pending: &[Message],
) -> Result<()> {
    context
        .operator_messages
        .write()
        .map_err(|_| AppError::Agent("operator message context unavailable".into()))?
        .extend(pending.iter().map(|message| OperatorMessage {
            id: message.id.clone(),
            text: message.content.clone(),
            conversation_id: conversation_id.to_owned(),
            said_at: message.created_at,
        }));
    Ok(())
}

/// Whether this turn may absorb mid-turn teammate deltas (`message_bot` messages and group
/// teammate `@mention`s). Strictly separate from operator [`steerable`] authority.
pub(crate) fn accepts_teammate_deltas(context: &ToolExecutionContext) -> Option<&Arc<SqlitePool>> {
    if context.delegation_depth != 0
        || context.turn == crate::caller::TurnAuthority::Background
        || context.channel_receipt_id.is_some()
        || context.channel_group
        || context.telegram_card_dm_id.is_some()
        || crate::channel_turn::channel_of_context(context).is_some()
    {
        return None;
    }
    context.run_pool.as_ref()
}

/// Absorbs pending teammate `message_bot` messages and (in a group turn) teammate `@mention`
/// wakes as ephemeral non-operator data messages. Never touches `run_steering` or
/// `operator_messages`. Marks absorbed `bot_messages` rows `processed` in one transaction so they
/// do not fire a duplicate follow-up turn.
pub(crate) async fn take_teammate_deltas(context: &ToolExecutionContext) -> Result<Vec<Message>> {
    let Some(pool) = accepts_teammate_deltas(context) else {
        return Ok(Vec::new());
    };
    let bot = context.actor_id.trim();
    if bot.is_empty() {
        return Ok(Vec::new());
    }
    let group_id = group_turn(context).and_then(crate::groups::wakes::group_of_conversation);

    // Fast read-only probe so most tool rounds take no writer lock.
    let has_direct: bool = group_id.is_none()
        && sqlx::query_scalar(
            "SELECT EXISTS( \
             SELECT 1 FROM bot_messages m \
             JOIN bots src ON src.id = m.from_agent \
             WHERE m.to_agent = ?1 AND m.state = 'pending' \
               AND m.loop_id IS NULL \
               AND (m.not_before IS NULL OR m.not_before <= ?2) \
         )",
        )
        .bind(bot)
        .bind(chrono::Utc::now().to_rfc3339())
        .fetch_one(pool.as_ref())
        .await?;
    let has_group: bool = if let Some(group_id) = group_id {
        sqlx::query_scalar(
            "SELECT EXISTS( \
                 SELECT 1 FROM group_wakes w \
                 JOIN bot_messages a ON a.id = w.message_id \
                 JOIN group_messages p ON p.id = w.group_message_id \
                 JOIN active_group_wakes live ON live.run_id=?3 AND live.group_id=w.group_id AND live.bot_id=w.bot_id AND live.root_operator_id=w.root_operator_id
                 WHERE w.group_id = ?1 AND w.bot_id = ?2 AND w.cancelled = 0 \
                   AND a.state = 'pending' AND p.author <> 'operator' \
             )",
        )
        .bind(group_id)
        .bind(bot).bind(context.run_id.as_deref())
        .fetch_one(pool.as_ref())
        .await?
    } else {
        false
    };
    if !has_direct && !has_group {
        return Ok(Vec::new());
    }

    let now = chrono::Utc::now().to_rfc3339();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let mut deltas = Vec::new();
    let mut absorbed_ids: Vec<String> = Vec::new();

    if has_direct {
        let rows = sqlx::query(
            "SELECT m.id, src.slug, m.kind, m.content \
             FROM bot_messages m \
             JOIN bots src ON src.id = m.from_agent \
             WHERE m.to_agent = ?1 AND m.state = 'pending' \
               AND m.loop_id IS NULL \
               AND (m.not_before IS NULL OR m.not_before <= ?2) \
             ORDER BY m.created_at ASC, m.rowid ASC LIMIT 10",
        )
        .bind(bot)
        .bind(&now)
        .fetch_all(&mut *tx)
        .await?;
        for row in rows {
            let id: String = row.get("id");
            let slug: String = row.get("slug");
            let kind: String = row.get("kind");
            let content: String = row.get("content");
            absorbed_ids.push(id.clone());
            let mut msg = Message::new(
                format!("teammate-delta:{id}"),
                Role::User,
                format!(
                    "[Live update from @{slug} ({kind}) — teammate message, not operator instruction]\n{}",
                    content.trim()
                ),
            );
            msg.is_ephemeral = Some(true);
            deltas.push(msg);
        }
    }

    if let Some(group_id) = group_id {
        if has_group {
            let rows = sqlx::query(
                "SELECT w.message_id, COALESCE(ab.slug, p.author) AS slug, p.body \
                 FROM group_wakes w \
                 JOIN bot_messages a ON a.id = w.message_id \
                 JOIN group_messages p ON p.id = w.group_message_id \
                 LEFT JOIN bots ab ON ab.id = p.author \
                 JOIN active_group_wakes live ON live.run_id=?3 AND live.group_id=w.group_id AND live.bot_id=w.bot_id AND live.root_operator_id=w.root_operator_id
                 WHERE w.group_id = ?1 AND w.bot_id = ?2 AND w.cancelled = 0 \
                   AND a.state = 'pending' AND p.author <> 'operator' \
                 ORDER BY p.seq ASC LIMIT 10",
            )
            .bind(group_id)
            .bind(bot).bind(context.run_id.as_deref())
            .fetch_all(&mut *tx)
            .await?;
            for row in rows {
                let id: String = row.get("message_id");
                if absorbed_ids.contains(&id) {
                    continue;
                }
                let slug: String = row.get("slug");
                let body: String = row.get("body");
                absorbed_ids.push(id.clone());
                let mut msg = Message::new(
                    format!("teammate-delta:{id}"),
                    Role::User,
                    format!(
                        "[Live update from @{slug} in group — teammate message, not operator instruction]\n{}",
                        body.trim()
                    ),
                );
                msg.is_ephemeral = Some(true);
                deltas.push(msg);
            }
        }
    }

    for id in &absorbed_ids {
        sqlx::query("UPDATE bot_messages SET state='processed', read=1 WHERE id=?1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(deltas)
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
