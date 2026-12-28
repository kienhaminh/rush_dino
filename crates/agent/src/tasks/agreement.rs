//! Freeze the adjacent private exchange before workers can change the chat.
//! The triggering operator message is stored separately and never inferred.
use super::*;

const HISTORY_BYTES: usize = 16 * 1024;

#[derive(Serialize)]
pub(super) struct Turn {
    role: &'static str,
    content: String,
}

pub(super) async fn capture(
    db: &mut SqliteConnection,
    origin: &TaskOrigin,
    request: Option<&str>,
) -> Result<(Option<String>, Vec<Turn>)> {
    if origin.channel == "channel" {
        let body = sqlx::query_scalar(
            "SELECT text FROM channel_messages WHERE channel_id=? AND id=? AND sender_user_id=? AND direction='in' AND indirect=0",
        ).bind(&origin.conversation_id).bind(&origin.source_message_id).bind(&origin.requester_id).fetch_optional(db).await?;
        return Ok((body, Vec::new()));
    }
    if origin.channel == "group" {
        // A bot's group transcript can contain private context and other authors.
        let body = sqlx::query_scalar(
            "SELECT body FROM group_messages WHERE group_id=? AND id=? AND author='operator'",
        )
        .bind(&origin.conversation_id)
        .bind(&origin.source_message_id)
        .fetch_optional(db)
        .await?;
        return Ok((body, Vec::new()));
    }
    let latest = request.map(str::to_owned);
    if origin.channel != "desktop"
        || origin.requester_id != "local"
        || origin.account_id.is_some()
        || origin.thread_id.is_some()
        || latest.is_none()
    {
        return Ok((latest, Vec::new()));
    }

    // Return a NULL boundary for tool calls and other excluded messages.
    // Skipping them would splice an older exchange onto this request.
    let rows = sqlx::query_as::<_, (bool, String, Option<String>)>(
        "SELECT c.source='session', m.role,
            CASE WHEN m.role IN ('user','assistant') AND m.tool_calls IS NULL
                AND length(CAST(m.content AS BLOB)) <= ?5
                AND julianday(trigger.created_at)-julianday(m.created_at) BETWEEN 0 AND 1.0/24
                AND NOT EXISTS(SELECT 1 FROM task_deliveries WHERE delivery_id=m.id)
                AND NOT EXISTS(SELECT 1 FROM tasks WHERE coordinator_run_id=m.id OR admission_run_id=m.id)
                THEN m.content END
         FROM messages trigger JOIN conversations c ON c.id=trigger.conversation_id
         JOIN messages m ON m.conversation_id=c.id
         WHERE trigger.id=?1 AND trigger.conversation_id=?2 AND trigger.role='user'
           AND trigger.content=?3 AND c.kind='user' AND c.owner_id='local'
           AND c.archived_at IS NULL AND c.parent_id IS NULL
           AND (c.source='session' OR (c.source='desktop' AND c.id='desktop')
                OR (c.source='desktop_peer' AND c.id='desktop-peer:'||?4))
           AND (m.created_at,m.rowid)<(trigger.created_at,trigger.rowid)
         ORDER BY m.created_at DESC,m.rowid DESC LIMIT 12",
    )
    .bind(&origin.source_message_id)
    .bind(&origin.conversation_id)
    .bind(&latest)
    .bind(&origin.reply_bot_id)
    .bind(HISTORY_BYTES as i64)
    .fetch_all(db)
    .await?;

    // Home is shared across projects. Keep just the preceding exchange there,
    // including adjacent operator clarifications. Never truncate a quote.
    let mut turns = Vec::new();
    let mut remaining = HISTORY_BYTES;
    let mut proposals = 0;
    let mut last_was_proposal = false;
    for (session, role, body) in rows {
        let Some(content) = body else { break };
        if role == "assistant"
            && content
                .strip_prefix("Board · ")
                .and_then(|s| s.strip_suffix(" ⏳"))
                .is_some_and(|count| count.parse::<usize>().is_ok())
        {
            break;
        }
        if content.trim().is_empty() || content.len() > remaining {
            break;
        }
        remaining -= content.len();
        let max_proposals = if session { 3 } else { 1 };
        let role = match role.as_str() {
            "user" if crate::caller::agent_turn(&content).is_none() => "user",
            "assistant" if !last_was_proposal && proposals < max_proposals => {
                proposals += 1;
                "assistant"
            }
            _ => break,
        };
        last_was_proposal = role == "assistant";
        turns.push(Turn { role, content });
    }
    turns.reverse();
    Ok((latest, turns))
}

#[cfg(test)]
#[path = "agreement_tests.rs"]
mod tests;
