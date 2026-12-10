//! Durable, attributed dialogue eligible for personal experience distillation.
//!
//! The receipt/run id is the identity of an exchange, rather than an answer id:
//! a retry or multiple public posts must not teach the same turn repeatedly.
use rushdino_common::Result;
use sqlx::SqlitePool;

#[derive(Debug, sqlx::FromRow)]
pub(super) struct Exchange {
    pub(super) bot_id: String,
    pub(super) account_id: String,
    pub(super) request_id: String,
    pub(super) question: String,
    pub(super) answer: String,
}

// Never hand tools, thinking, full transcripts, or unbounded strings to the distiller.
// All candidates are checked against the current bot incarnation and the processed PK.
const SOURCE_CTE: &str = r#"
WITH dm_ids AS (
    SELECT c.id, conn.agent_id AS bot_id, conn.allowed_chat_id,
           substr(c.id,length('telegram-dm:' || conn.agent_id || ':')+1) AS address
    FROM bot_telegram_connections conn JOIN conversations c
      ON substr(c.id,1,length('telegram-dm:' || conn.agent_id || ':'))='telegram-dm:' || conn.agent_id || ':'
    WHERE c.source='telegram_dm' AND c.kind='user' AND c.owner_id='local' AND c.parent_id IS NULL
), paired_dms AS (
    SELECT id,bot_id FROM dm_ids WHERE instr(address,':')>1
      AND substr(address,1,instr(address,':')-1) NOT GLOB '*[^0-9]*'
      AND substr(address,instr(address,':')+1)=CAST(allowed_chat_id AS TEXT)
), candidates AS (
    -- Home and paired DM peer inbox requests have explicit request/reply identities.
    SELECT b.id AS bot_id, b.account_id AS account_id, 'inbox:' || q.id AS request_id, q.created_at AS at,
           substr(q.content,1,2000) AS question, substr(a.content,1,2000) AS answer
    FROM bot_experience_queue queue CROSS JOIN agent_messages q ON q.id=queue.source_id
    JOIN bots b ON b.id=queue.bot_id AND b.id=q.to_agent AND b.id<>'main'
    JOIN agent_messages a ON a.id=(SELECT reply.id FROM agent_messages reply
        WHERE reply.reply_to_message_id=q.id AND reply.from_agent=q.to_agent
          AND reply.to_agent='operator' AND reply.kind='deliverable'
        ORDER BY reply.created_at,reply.id LIMIT 1)
    WHERE queue.source_kind='private_inbox' AND q.from_agent='operator' AND q.kind='request' AND q.reply_to_message_id IS NULL
      AND q.state='processed' AND q.loop_id IS NULL
      AND julianday(q.created_at)>=julianday(b.created_at)
      AND ((q.root_chat_conversation_id IS NULL AND EXISTS (
           SELECT 1 FROM conversations c WHERE c.id='desktop-peer:' || b.id
             AND c.source='desktop_peer' AND c.kind='user' AND c.owner_id='local'))
        OR EXISTS (SELECT 1 FROM paired_dms d WHERE d.bot_id=b.id AND d.id=q.root_chat_conversation_id))
    UNION ALL
    -- Main Home and DM use completed run input/output; agent-started inputs carry a server marker.
    SELECT b.id, b.account_id, 'run:' || r.id, r.created_at, substr(r.input_text,1,2000), substr(r.output_text,1,2000)
    FROM bot_experience_queue queue CROSS JOIN runtime_runs r ON r.id=queue.source_id
    JOIN bots b ON b.id=queue.bot_id AND b.id='main'
    JOIN conversations c ON c.id=r.conversation_id AND c.owner_id='local' AND c.kind='user'
    WHERE queue.source_kind='office' AND r.kind='assistant' AND r.state='completed' AND r.source IS NULL
      AND r.parent_run_id IS NULL AND r.input_text NOT LIKE '[Started by agent %'
      AND julianday(r.created_at)>=julianday(b.created_at)
      AND ((c.id='desktop' AND c.source='desktop') OR (c.source='session' AND c.parent_id IS NULL) OR
        EXISTS (SELECT 1 FROM paired_dms d WHERE d.bot_id=b.id AND d.id=c.id))
    UNION ALL
    -- A peer's public delivery is tied to the exact admitted per-bot request.
    SELECT b.id, b.account_id, 'inbox:' || q.id, q.created_at, substr(m.text,1,2000), substr(o.text,1,2000)
    FROM bot_experience_queue queue CROSS JOIN agent_messages q ON q.id=queue.source_id
    JOIN bots b ON b.id=queue.bot_id AND b.id=q.to_agent
    JOIN channel_message_turns t ON t.agent_message_id=q.id AND t.bot_id=b.id
    JOIN channel_messages m ON m.id=t.inbound_id
    JOIN channels c ON c.id=m.channel_id AND c.platform='telegram' AND c.kind IN ('group','topic','dm') AND c.state='active'
    JOIN agent_messages a ON a.id=(SELECT reply.id FROM agent_messages reply
        JOIN channel_messages sent ON sent.source_ref='agent_message:' || reply.id
          AND sent.channel_id=c.id AND sent.bot_id=b.id AND sent.direction='out'
          AND sent.state='sent' AND sent.error IS NULL AND sent.platform_message_id IS NOT NULL
        WHERE reply.reply_to_message_id=q.id AND reply.from_agent=b.id
          AND reply.to_agent='channel:' || c.id AND reply.kind='deliverable'
        ORDER BY reply.created_at,reply.id LIMIT 1)
    JOIN channel_messages o ON o.source_ref='agent_message:' || a.id
    WHERE queue.source_kind='channel_inbox' AND q.from_agent='channel:' || c.id AND q.kind='request' AND q.state='processed'
      AND q.loop_id IS NULL AND julianday(q.created_at)>=julianday(b.created_at)
      AND ((m.direction='in' AND m.state='routed' AND m.error IS NULL
            AND length(trim(COALESCE(m.sender_user_id,'')))>0
            AND length(trim(COALESCE(m.platform_message_id,'')))>0
            AND m.platform_message_id NOT LIKE 'callback:%'
            AND NOT EXISTS (SELECT 1 FROM channel_participants p WHERE p.platform='telegram'
                AND p.platform_user_id=m.sender_user_id AND p.role='blocked'))
        OR (m.direction='out' AND m.state='sent' AND m.error IS NULL AND m.bot_id<>b.id
            AND m.next_bot_id=b.id AND EXISTS (SELECT 1 FROM channel_messages root
                WHERE root.id=m.discussion_root_id AND root.channel_id=c.id AND root.direction='in'
                  AND root.state='routed' AND root.error IS NULL
                  AND length(trim(COALESCE(root.sender_user_id,'')))>0
                  AND NOT EXISTS (SELECT 1 FROM channel_participants p WHERE p.platform='telegram'
                    AND p.platform_user_id=root.sender_user_id AND p.role='blocked'))))
    UNION ALL
    -- Main group messages with an explicit run-linked public notification.
    SELECT b.id, b.account_id, COALESCE((SELECT 'inbox:' || t.agent_message_id FROM channel_message_turns t
                          WHERE t.inbound_id=m.id AND t.bot_id='main'), 'run:' || r.id),
           r.created_at, substr(m.text,1,2000), substr(o.text,1,2000)
    FROM bot_experience_queue queue CROSS JOIN runtime_runs r ON r.id=queue.source_id
    JOIN bots b ON b.id=queue.bot_id AND b.id='main'
    JOIN channel_turn_runs tr ON tr.run_id=r.id
    JOIN channel_messages m ON m.id=tr.inbound_id
    JOIN channels c ON c.id=m.channel_id AND c.conversation_id=r.conversation_id
      AND c.platform='telegram' AND c.kind IN ('group','topic','dm') AND c.state='active'
    JOIN user_notifications n ON n.run_id=r.id AND n.final_message_id IS NOT NULL
    JOIN channel_messages o ON o.source_ref='notification:' || n.id AND o.channel_id=c.id
      AND o.bot_id='main' AND o.direction='out' AND o.state='sent' AND o.error IS NULL
      AND o.platform_message_id IS NOT NULL
    WHERE queue.source_kind='channel_run' AND r.kind='assistant' AND r.state='completed' AND julianday(r.created_at)>=julianday(b.created_at)
      AND m.direction='in' AND m.state='routed' AND m.error IS NULL
      AND length(trim(COALESCE(m.sender_user_id,'')))>0
      AND length(trim(COALESCE(m.platform_message_id,'')))>0
            AND m.platform_message_id NOT LIKE 'callback:%'
      AND NOT EXISTS (SELECT 1 FROM channel_participants p WHERE p.platform='telegram'
          AND p.platform_user_id=m.sender_user_id AND p.role='blocked')
)
"#;

const ELIGIBILITY: &str = r#"length(trim(question))>0 AND length(trim(answer))>0
  AND upper(trim(answer))<>'[NO_REPLY]'
  AND NOT EXISTS (SELECT 1 FROM bot_experience_failures f
                  WHERE f.bot_id=x.bot_id AND f.request_id=x.request_id
                    AND julianday(f.retry_after)>julianday('now'))
  AND NOT EXISTS (SELECT 1 FROM bot_experience_processed p
                  WHERE p.bot_id=x.bot_id AND p.request_id=x.request_id)
"#;

const PAGE_SUFFIX: &str = r#"
GROUP BY bot_id,account_id,request_id
), ranked AS (
SELECT *, row_number() OVER (PARTITION BY bot_id ORDER BY at,request_id) AS oldest,
       count(*) OVER (PARTITION BY bot_id) AS total
FROM eligible
)
SELECT r.bot_id,r.account_id,r.request_id,r.question,r.answer FROM ranked r
LEFT JOIN bot_experience_failures f ON f.bot_id=r.bot_id AND f.request_id=r.request_id
-- Interleave new conversations with backlog across bots. Fresh work precedes retries.
ORDER BY f.retry_after IS NOT NULL, min(2*oldest-1, 2*(total-oldest+1)), at,r.bot_id,r.request_id LIMIT ?1
"#;

pub(super) async fn pending(pool: &SqlitePool, limit: i64) -> Result<Vec<Exchange>> {
    if limit <= 0 {
        return Ok(Vec::new());
    }
    let query = format!("{SOURCE_CTE}, eligible AS (SELECT bot_id,account_id,request_id,question,answer, min(at) AS at FROM candidates x WHERE {ELIGIBILITY} {PAGE_SUFFIX}");
    Ok(sqlx::query_as::<_, Exchange>(&query)
        .bind(limit.min(100))
        .fetch_all(pool)
        .await?)
}

pub(super) async fn has_pending(pool: &SqlitePool) -> Result<bool> {
    let query = format!(
        "{SOURCE_CTE} SELECT EXISTS (SELECT 1 FROM candidates x WHERE {ELIGIBILITY} LIMIT 1)"
    );
    Ok(sqlx::query_scalar::<_, bool>(&query)
        .fetch_one(pool)
        .await?)
}

#[cfg(test)]
#[path = "experience_sources_tests.rs"]
mod tests;
