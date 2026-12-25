//! Public actions for the visible work log. Never guess which message triggered
//! a turn from its timestamp, the latest message, or the model's prompt.
use std::collections::HashMap;

use rushdino_common::Result;
use rushdino_security::SecretRedactor;
use serde::Serialize;
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};

use super::{title, BotTask, USAGE_SPANS};
use rushdino_agent::channel_turn::{channel_of_conversation, NO_REPLY};

#[derive(Clone, Debug, Serialize)]
pub struct TaskChannel {
    pub platform: String,
    pub title: Option<String>,
    pub outcome: Option<ChannelOutcome>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelOutcome {
    Replied,
    Reacted,
    RepliedAndReacted,
    DeliveryFailed,
    NoReply,
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct Source {
    channel: String,
    run: Option<String>,
    receipt: Option<String>,
    completed: bool,
}

impl Source {
    pub(super) fn from_row(row: &SqliteRow, state: &str) -> Option<Self> {
        let channel = channel_of_conversation(row.get::<Option<&str>, _>("conversation_id")?)?;
        Some(Self {
            channel: channel.to_owned(),
            run: row.get("run_id"),
            receipt: row.get("message_id"),
            completed: state == "completed",
        })
    }
}

// Main has a run-to-message link. Inbox turns have a per-bot receipt, including
// when several bots take the same message. Only count deliveries on this channel.
const CHANNELS: &str = r#"
turns AS MATERIALIZED (
    SELECT j.key AS trace, c.id, c.platform, c.title, c.conversation_id,
           CASE WHEN trim(s.input_excerpt) <> '' THEN m.text END AS message,
           j.value ->> 'run' AS run,
           j.value ->> 'completed' AND s.status = 'ok' AND
               upper(trim(s.output_excerpt, char(9,10,13,32))) = ?3 AS silent,
           COALESCE(t.agent_message_id, m.agent_message_id, m.id) AS receipt
    FROM json_each(?1) j JOIN channels c ON c.id = j.value ->> 'channel'
    JOIN spans s ON s.trace_id = j.key AND s.kind = 'request' AND s.parent_span_id IS NULL AND s.usage_agent_id = ?2
    LEFT JOIN channel_turn_runs tr ON ?2 = COALESCE((SELECT id FROM bots WHERE is_main=1), 'main') AND tr.run_id = j.value ->> 'run'
    LEFT JOIN channel_message_turns p ON p.agent_message_id = j.value ->> 'receipt' AND p.bot_id = ?2
    LEFT JOIN channel_messages m ON m.channel_id = c.id AND m.id = COALESCE(tr.inbound_id, p.inbound_id)
    LEFT JOIN channel_message_turns t ON t.inbound_id = m.id AND t.bot_id = ?2
), tools AS MATERIALIZED (
    SELECT t.trace, t.id, s.name, CASE WHEN json_valid(s.output_excerpt) THEN s.output_excerpt END AS result
    FROM turns t CROSS JOIN spans s ON s.trace_id = t.trace AND s.usage_agent_id = ?2
    WHERE s.kind = 'tool_call' AND s.status = 'ok' AND s.name = 'channel_send'
), sources AS (
    SELECT t.trace, 'notification:' || n.id AS ref FROM turns t JOIN user_notifications n
        ON ?2 = COALESCE((SELECT id FROM bots WHERE is_main=1), 'main') AND n.run_id = t.run AND n.conversation_id = t.conversation_id
        AND upper(trim(n.text, char(9,10,13,32))) <> ?3
    UNION ALL
    SELECT t.trace, 'agent_message:' || a.id FROM turns t JOIN bot_messages a
        ON a.reply_to_message_id = t.receipt AND a.from_agent = ?2 AND a.to_agent = 'channel:' || t.id
        AND upper(trim(a.content, char(9,10,13,32))) <> ?3
    UNION ALL
    SELECT trace, 'tool:' || (result ->> 'message_id') FROM tools
        WHERE name = 'channel_send' AND result ->> 'channel_id' = id AND result ->> 'queued' = 1
), actions AS (
    SELECT trace, 'reacted' AS action FROM tools WHERE name = 'channel_send' AND result ->> 'reacted' = 1
    UNION ALL
    SELECT trace, 'sent' FROM tools WHERE name = 'channel_send' AND result ->> 'channel_id' = id
        AND result ->> 'sent' = 1 AND result ->> 'edited' = 0 AND result ->> 'message_id' <> ''
    UNION ALL
    SELECT trace, 'unknown' FROM tools WHERE name = 'channel_send' AND result IS NULL
    UNION ALL
    SELECT t.trace, CASE WHEN o.id IS NULL OR (o.state = 'sent' AND (o.error IS NOT NULL OR
        COALESCE(trim(o.platform_message_id),'') = '')) THEN 'unknown' ELSE o.state END
    FROM sources s JOIN turns t ON t.trace = s.trace
    LEFT JOIN channel_messages o ON o.source_ref = s.ref AND o.direction = 'out' AND o.bot_id = ?2 AND o.channel_id = t.id
)
SELECT t.*, max(a.action = 'reacted') AS reacted, max(a.action = 'sent') AS sent,
       max(a.action = 'failed') AS failed, max(a.action IN ('pending','sending','unknown')) AS pending
FROM turns t LEFT JOIN actions a ON a.trace = t.trace GROUP BY t.trace
"#;

fn outcome(row: &SqliteRow) -> Option<ChannelOutcome> {
    let has = |key: &str| row.get::<Option<bool>, _>(key).unwrap_or(false);
    match (has("sent"), has("reacted")) {
        (true, true) => Some(ChannelOutcome::RepliedAndReacted),
        (true, false) => Some(ChannelOutcome::Replied),
        (false, _) if has("failed") => Some(ChannelOutcome::DeliveryFailed),
        (false, true) => Some(ChannelOutcome::Reacted),
        _ if has("silent") && !has("pending") => Some(ChannelOutcome::NoReply),
        _ => None,
    }
}

pub(super) async fn enrich(
    pool: &SqlitePool,
    agent_id: &str,
    tasks: &mut [BotTask],
    redactor: &SecretRedactor,
) -> Result<()> {
    let sources: HashMap<_, _> = tasks
        .iter()
        .flat_map(|task| &task.traces)
        .filter_map(|t| Some((&t.trace_id, t.source.as_ref()?)))
        .collect();
    let mut rows = HashMap::new();
    if !sources.is_empty() {
        let query = format!("WITH spans AS NOT MATERIALIZED ({USAGE_SPANS}), {CHANNELS}");
        for row in sqlx::query(&query)
            .bind(serde_json::json!(sources).to_string())
            .bind(agent_id)
            .bind(NO_REPLY)
            .fetch_all(pool)
            .await?
        {
            rows.insert(row.get::<String, _>("trace"), row);
        }
    }
    for task in tasks {
        for trace in &mut task.traces {
            if trace.title.starts_with("[Started by agent channel:") {
                trace.title = "Channel message".into();
            }
            let Some(row) = rows.get(&trace.trace_id) else {
                continue;
            };
            let excerpt = |key: &str| {
                row.get::<Option<&str>, _>(key)
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| title(Some(redactor.redact(s))))
            };
            if let Some(message) = excerpt("message") {
                trace.title = message;
            }
            trace.channel = Some(TaskChannel {
                platform: row.get("platform"),
                title: excerpt("title"),
                outcome: outcome(row),
            });
        }
        let Some(first) = task.traces.first() else {
            continue;
        };
        task.title.clone_from(&first.title);
        let (Some(source), Some(mut channel)) = (&first.source, first.channel.clone()) else {
            continue;
        };
        if task.traces.iter().all(|t| {
            t.source
                .as_ref()
                .is_some_and(|s| s.channel == source.channel)
        }) {
            if task
                .traces
                .iter()
                .any(|t| t.channel.as_ref().and_then(|c| c.outcome) != channel.outcome)
            {
                channel.outcome = None;
            }
            task.channel = Some(channel);
        }
    }
    Ok(())
}
