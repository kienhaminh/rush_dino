//! Immutable, non-authoritative conversation references captured at run admission.

use rushdino_common::Result;
use serde_json::{json, Value};
use sqlx::{Row, SqliteConnection, SqlitePool};

const MAX_MESSAGES: usize = 24;
const MAX_BYTES: usize = 9000;
pub(crate) const MAX_COMMAND_BYTES: usize = 1024;
pub(crate) const MAX_ACTION_BYTES: usize = 1300;

pub(crate) async fn capture(conn: &mut SqliteConnection, conversation_id: &str) -> Result<Value> {
    let rows = sqlx::query("SELECT id, role, content, created_at FROM messages WHERE conversation_id = ? AND role IN ('user', 'assistant') AND trim(content) != '' AND (role = 'user' OR tool_calls IS NULL OR tool_calls = '[]') ORDER BY created_at DESC, rowid DESC LIMIT 25")
        .bind(conversation_id).fetch_all(&mut *conn).await?;
    let mut messages = Vec::new();
    let mut omitted = rows.len() > MAX_MESSAGES;
    for row in rows.iter().take(MAX_MESSAGES) {
        let message = json!({"id": row.try_get::<String,_>("id")?, "role": row.try_get::<String,_>("role")?, "content": row.try_get::<String,_>("content")?, "created_at": row.try_get::<String,_>("created_at")?});
        messages.push(message);
        let candidate = json!({"status":"available", "reference_only":true, "omitted_older":false, "messages":messages});
        if candidate.to_string().len() > MAX_BYTES {
            messages.pop();
            if messages.is_empty() {
                return Ok(
                    json!({"status":"unavailable", "reference_only":true, "reason":"newest_message_too_large"}),
                );
            }
            omitted = true;
            break;
        }
    }
    messages.reverse();
    let mut reference = json!({"status":"available", "reference_only":true, "omitted_older":omitted, "messages":messages});
    if let Some(action) = previous_denied_action(conn, conversation_id).await? {
        reference["previous_denied_action"] = action;
    }
    Ok(reference)
}

async fn previous_denied_action(
    conn: &mut SqliteConnection,
    conversation_id: &str,
) -> Result<Option<Value>> {
    let row = sqlx::query("SELECT s.id, s.run_id, s.completed_at, CASE WHEN json_type(s.evidence_json, '$.command') = 'text' AND length(CAST(json_extract(s.evidence_json, '$.command') AS BLOB)) <= ? THEN json_extract(s.evidence_json, '$.command') END AS command FROM shell_reviews s JOIN runtime_runs r ON r.id=s.run_id WHERE r.conversation_id=? AND r.kind='assistant' AND r.parent_run_id IS NULL AND r.source IS NULL AND r.input_text IS NOT NULL AND instr(r.input_text, '[Started by agent ') != 1 AND s.agent_id='main' AND s.status='completed' AND s.completed_at IS NOT NULL AND json_extract(s.assessment_json, '$.outcome')='deny' ORDER BY s.completed_at DESC, s.rowid DESC LIMIT 1")
        .bind(MAX_COMMAND_BYTES as i64).bind(conversation_id).fetch_optional(&mut *conn).await?;
    let Some(row) = row else { return Ok(None) };
    let command: Option<String> = row.try_get("command")?;
    let unavailable =
        |reason| json!({"reference_only":true, "status":"unavailable", "reason":reason});
    let Some(command) = command else {
        return Ok(Some(unavailable("command_unavailable")));
    };
    if command.trim().is_empty() {
        return Ok(Some(unavailable("command_unavailable")));
    }
    if command.contains("[REDACTED:") {
        return Ok(Some(unavailable("redacted_command")));
    }
    let redactor = crate::tracing::redact::ExcerptRedactor::new(Vec::new(), MAX_COMMAND_BYTES);
    let (safe, truncated) = redactor.redact_with_limit(&command, MAX_COMMAND_BYTES);
    if truncated || safe != command {
        return Ok(Some(unavailable("redacted_command")));
    }
    let action = json!({"reference_only":true, "status":"available", "review_id":row.try_get::<String,_>("id")?, "run_id":row.try_get::<String,_>("run_id")?, "command":command, "completed_at":row.try_get::<String,_>("completed_at")?});
    Ok(Some(if action.to_string().len() <= MAX_ACTION_BYTES {
        action
    } else {
        unavailable("action_too_large")
    }))
}

pub(crate) async fn load(
    pool: &SqlitePool,
    run_id: Option<&str>,
    task: &str,
    agent: &str,
) -> Result<Option<Value>> {
    let Some(run_id) =
        run_id.filter(|_| agent == "main" && crate::caller::agent_turn(task).is_none())
    else {
        return Ok(None);
    };
    let execution_conversation =
        if let Some(context) = crate::runtime_context::current_tool_execution_context() {
            if context.actor_id != "main"
                || context.turn != crate::caller::Turn::Main
                || context.delegation_depth != 0
                || context.run_id.as_deref() != Some(run_id)
                || context.permission_task.as_deref() != Some(task)
            {
                return Ok(None);
            }
            let Some(conversation) = context.conversation_id else {
                return Ok(None);
            };
            Some(conversation)
        } else {
            None
        };
    let value: Option<String> = sqlx::query_scalar("SELECT r.review_reference_json FROM runtime_runs r JOIN conversations c ON c.id = r.conversation_id WHERE r.id = ? AND r.kind = 'assistant' AND r.input_text = ? AND r.parent_run_id IS NULL AND r.source IS NULL AND c.parent_id IS NULL AND c.owner_id = 'local' AND c.kind = 'user' AND c.source IN ('desktop', 'session') AND (? IS NULL OR r.conversation_id = ?)")
        .bind(run_id).bind(task).bind(&execution_conversation).bind(&execution_conversation).fetch_optional(pool).await?.flatten();
    let Some(value) = value else { return Ok(None) };
    let mut reference: Value = serde_json::from_str(&value).map_err(|error| {
        rushdino_common::AppError::Agent(format!("invalid stored review reference: {error}"))
    })?;
    let rows = sqlx::query("SELECT m.id,CASE WHEN length(CAST(m.content AS BLOB))<=? THEN m.content END AS content,m.created_at FROM run_steering s JOIN messages m ON m.id=s.message_id WHERE s.run_id=? ORDER BY s.sequence LIMIT ?")
        .bind(MAX_BYTES as i64).bind(run_id).bind((MAX_MESSAGES + 1) as i64).fetch_all(pool).await?;
    if !rows.is_empty() && reference.is_object() {
        // New text is assessment context, not a replacement for the frozen grant or an Allow.
        let unavailable = || json!({"status":"unavailable", "reference_only":true, "reason":"steering_reference_too_large"});
        let original_count = reference["messages"].as_array().map_or(0, Vec::len);
        if original_count + rows.len() > MAX_MESSAGES {
            return Ok(Some(unavailable()));
        }
        reference["steering"] = json!([]);
        for row in rows {
            let Some(content) = row.get::<Option<String>, _>("content") else {
                return Ok(Some(unavailable()));
            };
            reference["steering"]
                .as_array_mut()
                .expect("steering array")
                .push(json!({
                    "id":row.get::<String,_>("id"), "content":content,
                    "created_at":row.get::<String,_>("created_at"), "reference_only":true,
                }));
            if reference.to_string().len() > MAX_BYTES {
                return Ok(Some(unavailable()));
            }
        }
    }
    Ok(Some(reference))
}

#[cfg(test)]
#[path = "approval_reference_tests.rs"]
mod tests;
