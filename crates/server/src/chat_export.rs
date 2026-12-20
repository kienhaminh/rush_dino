//! Chats as JSON Lines, to read or score them outside RushDino (`rushdino sessions export`,
//! Settings › Server › Export chats…). Each line is one conversation with what happened in it
//! during the chosen time range: its messages (tool calls with their full arguments and
//! results), its runs with their events, and the recorded tool calls with Jev's scores.
//!
//! Every conversation kind is included, bots' inbox lanes and channel chats too, because an
//! evaluation needs the turns bots took for each other as much as the operator's own chats.
//! Traces are left out: they are deleted after `tracing.retention_days`, and a line keeps the
//! trace id of each message and run for reading one while it is still kept.

use std::collections::HashMap;

use serde::Serialize;
use serde_json::Value;
use sqlx::{Row, SqlitePool};

use rushdino_common::{AppError, Result};

/// The `version` every line carries; it changes when a field changes meaning or goes away.
pub(crate) const FORMAT_VERSION: u32 = 1;

/// The response header that says how many lines (chats) the export holds.
pub(crate) const COUNT_HEADER: &str = "x-rushdino-chats";

/// Matches rows whose `column` is in the range bound at `?{from}` (inclusive) and the parameter
/// after it (exclusive). Stored times mix `+00:00` and `Z` offsets, so they compare as instants.
fn in_range(column: &str, from: u8) -> String {
    let until = from + 1;
    format!(
        "(?{from} IS NULL OR julianday({column}) >= julianday(?{from})) \
         AND (?{until} IS NULL OR julianday({column}) < julianday(?{until}))"
    )
}

/// Which chats an export holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Filter {
    /// Only the conversations this bot works in (a bot id).
    pub bot: Option<String>,
    /// Activity from this instant on, inclusive (RFC 3339, UTC).
    pub since: Option<String>,
    /// Activity before this instant (RFC 3339, UTC).
    pub until: Option<String>,
}

impl Filter {
    /// Checks the range: each end an RFC 3339 instant, and `since` before `until`.
    pub(crate) fn new(
        bot: Option<String>,
        since: Option<&str>,
        until: Option<&str>,
    ) -> Result<Self> {
        let instant = |name: &str, value: Option<&str>| {
            value
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|value| {
                    chrono::DateTime::parse_from_rfc3339(value)
                        .map(|at| at.with_timezone(&chrono::Utc))
                        .map_err(|_| {
                            AppError::Validation(format!(
                                "{name} must be an RFC 3339 time such as 2026-12-01T00:00:00Z"
                            ))
                        })
                })
                .transpose()
        };
        let since = instant("since", since)?;
        let until = instant("until", until)?;
        if let (Some(since), Some(until)) = (since, until) {
            if since >= until {
                return Err(AppError::Validation("since must be before until".into()));
            }
        }
        let text = |at: chrono::DateTime<chrono::Utc>| {
            at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        };
        Ok(Self {
            bot: bot.filter(|bot| !bot.trim().is_empty()),
            since: since.map(text),
            until: until.map(text),
        })
    }
}

/// The bots a line can name: their display names, and the ids behind slugs and Main.
#[derive(Debug, Clone, Default)]
pub(crate) struct Bots {
    main_id: String,
    names: HashMap<String, String>,
    slugs: HashMap<String, String>,
}

impl Bots {
    pub(crate) async fn load(pool: &SqlitePool) -> Result<Self> {
        let mut bots = Self::default();
        for row in sqlx::query("SELECT id, slug, display_name, is_main FROM bots")
            .fetch_all(pool)
            .await?
        {
            let id: String = row.try_get("id")?;
            let slug: String = row.try_get("slug")?;
            let name: String = row.try_get("display_name")?;
            if row.try_get::<i64, _>("is_main")? == 1 {
                bots.main_id = id.clone();
            }
            if !slug.is_empty() {
                bots.slugs.insert(slug.clone(), id.clone());
            }
            let name = [name, slug]
                .into_iter()
                .find(|name| !name.trim().is_empty())
                .unwrap_or_else(|| id.clone());
            bots.names.insert(id, name);
        }
        Ok(bots)
    }

    /// The id a conversation id names a bot by: a bot id stays, a slug (`main` included) maps
    /// to its bot, and a bot that is gone keeps the name it had.
    fn id_of(&self, named: &str) -> String {
        if self.names.contains_key(named) {
            return named.to_owned();
        }
        if named == "main" && !self.main_id.is_empty() {
            return self.main_id.clone();
        }
        self.slugs
            .get(named)
            .cloned()
            .unwrap_or_else(|| named.to_owned())
    }

    fn name_of(&self, id: &str) -> String {
        self.names.get(id).cloned().unwrap_or_else(|| id.to_owned())
    }

    /// The bot whose turns a conversation holds, read from how RushDino names conversations:
    /// a bot's inbox lanes `inbox-<bot>[@<chat>]`, its Home chat `desktop-peer:<bot>`, its
    /// Telegram DMs `telegram-dm:<bot>:…` and its own agent conversation `<bot>` belong to it;
    /// the desktop chat, CLI sessions and channels' own conversations `channel-<id>` are Main's.
    /// Anything else (a routine's or Dreaming's work, say) belongs to no one bot.
    pub(crate) fn bot_of(&self, id: &str, kind: &str, source: &str) -> Option<String> {
        let named = if let Some(lane) = id.strip_prefix("inbox-") {
            lane.split('@').next()
        } else if let Some(bot) = id.strip_prefix("desktop-peer:") {
            Some(bot)
        } else if let Some(rest) = id.strip_prefix("telegram-dm:") {
            rest.split(':').next()
        } else if kind == "agent" && source == "agent" && self.names.contains_key(id) {
            Some(id)
        } else {
            None
        };
        if let Some(named) = named.filter(|named| !named.is_empty()) {
            return Some(self.id_of(named));
        }
        let main = (kind == "user"
            && (matches!(source, "desktop" | "session")
                || (source == "channel" && id.starts_with("channel-"))))
        .then(|| self.main_id.clone());
        main.filter(|main| !main.is_empty())
    }
}

/// One conversation an export holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Chat {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub source: String,
    pub created_at: String,
    pub updated_at: String,
    pub archived_at: Option<String>,
    pub bot: Option<String>,
}

/// The conversations with a message in the filter's range and, with a bot, that bot's own,
/// earliest activity in the range first.
pub(crate) async fn chats(pool: &SqlitePool, filter: &Filter, bots: &Bots) -> Result<Vec<Chat>> {
    let sql = format!(
        "SELECT c.id, c.title, c.kind, c.source, c.created_at, c.updated_at, c.archived_at \
         FROM conversations c JOIN ( \
             SELECT conversation_id, MIN(julianday(created_at)) AS first_at FROM messages \
             WHERE {} GROUP BY conversation_id \
         ) m ON m.conversation_id = c.id \
         ORDER BY m.first_at, c.id",
        in_range("created_at", 1)
    );
    let rows = sqlx::query(&sql)
        .bind(&filter.since)
        .bind(&filter.until)
        .fetch_all(pool)
        .await?;
    let mut chats = Vec::with_capacity(rows.len());
    for row in rows {
        let id: String = row.try_get("id")?;
        let kind: String = row.try_get("kind")?;
        let source: String = row.try_get("source")?;
        let bot = bots.bot_of(&id, &kind, &source);
        if filter.bot.is_some() && bot != filter.bot {
            continue;
        }
        chats.push(Chat {
            title: row.try_get("title")?,
            created_at: row.try_get("created_at")?,
            updated_at: row.try_get("updated_at")?,
            archived_at: row.try_get("archived_at")?,
            id,
            kind,
            source,
            bot,
        });
    }
    Ok(chats)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Line<'a> {
    version: u32,
    conversation: ConversationOut<'a>,
    bot: Option<BotOut>,
    messages: Vec<MessageOut>,
    runs: Vec<RunOut>,
    tool_calls: Vec<ToolCallOut>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ConversationOut<'a> {
    id: &'a str,
    title: &'a str,
    kind: &'a str,
    source: &'a str,
    created_at: &'a str,
    updated_at: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    archived_at: Option<&'a str>,
}

#[derive(Serialize)]
struct BotOut {
    id: String,
    name: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MessageOut {
    id: String,
    role: String,
    content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    thinking: Option<String>,
    /// The calls an assistant message makes, with their full arguments.
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_calls: Option<Value>,
    /// On a tool message: the call it answers. Its content is the full result.
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_call_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    trace_id: Option<String>,
    created_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RunOut {
    id: String,
    kind: String,
    state: String,
    title: String,
    provider: String,
    model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    input: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_run_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    trace_id: Option<String>,
    created_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    completed_at: Option<String>,
    events: Vec<EventOut>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EventOut {
    #[serde(rename = "type")]
    event_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    created_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ToolCallOut {
    tool_call_id: String,
    tool: String,
    bot_id: String,
    provider: String,
    model: String,
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    failure_kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    failure_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<i64>,
    repeat_count: i64,
    /// Shortened and redacted; the message's `toolCalls` hold the full arguments.
    arguments_excerpt: String,
    /// Shortened and redacted; the tool message holds the full result.
    #[serde(skip_serializing_if = "Option::is_none")]
    result_excerpt: Option<String>,
    judge: JudgeOut,
    #[serde(skip_serializing_if = "Option::is_none")]
    trace_id: Option<String>,
    created_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    completed_at: Option<String>,
}

/// Jev's scores for one tool call, each from 0 to 1, once `status` is `evaluated`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct JudgeOut {
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    relevance: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    arguments_alignment: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    usefulness: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
}

/// One chat as its JSON line, newline included.
pub(crate) async fn line(
    pool: &SqlitePool,
    chat: &Chat,
    filter: &Filter,
    bots: &Bots,
) -> Result<String> {
    let line = Line {
        version: FORMAT_VERSION,
        conversation: ConversationOut {
            id: &chat.id,
            title: &chat.title,
            kind: &chat.kind,
            source: &chat.source,
            created_at: &chat.created_at,
            updated_at: &chat.updated_at,
            archived_at: chat.archived_at.as_deref(),
        },
        bot: chat.bot.as_ref().map(|id| BotOut {
            id: id.clone(),
            name: bots.name_of(id),
        }),
        messages: messages(pool, &chat.id, filter).await?,
        runs: runs(pool, &chat.id, filter).await?,
        tool_calls: tool_calls(pool, &chat.id, filter).await?,
    };
    let mut text = serde_json::to_string(&line)
        .map_err(|error| AppError::Agent(format!("cannot write a chat line: {error}")))?;
    text.push('\n');
    Ok(text)
}

async fn messages(pool: &SqlitePool, chat: &str, filter: &Filter) -> Result<Vec<MessageOut>> {
    let sql = format!(
        "SELECT m.id, m.role, m.content, m.thinking, m.tool_calls, m.created_at, l.trace_id \
         FROM messages m LEFT JOIN trace_message_links l ON l.message_id = m.id \
         WHERE m.conversation_id = ?1 AND {} ORDER BY m.created_at, m.rowid",
        in_range("m.created_at", 2)
    );
    let rows = sqlx::query(&sql)
        .bind(chat)
        .bind(&filter.since)
        .bind(&filter.until)
        .fetch_all(pool)
        .await?;
    rows.into_iter()
        .map(|row| {
            let id: String = row.try_get("id")?;
            let role: String = row.try_get("role")?;
            let tool_calls = row
                .try_get::<Option<String>, _>("tool_calls")?
                .map(|raw| serde_json::from_str(&raw).unwrap_or(Value::String(raw)));
            Ok(MessageOut {
                tool_call_id: (role == "tool").then(|| id.clone()),
                id,
                role,
                content: row.try_get("content")?,
                thinking: row
                    .try_get::<Option<String>, _>("thinking")?
                    .filter(|text| !text.is_empty()),
                tool_calls,
                trace_id: row.try_get("trace_id")?,
                created_at: row.try_get("created_at")?,
            })
        })
        .collect()
}

async fn runs(pool: &SqlitePool, chat: &str, filter: &Filter) -> Result<Vec<RunOut>> {
    let in_range = in_range("r.created_at", 2);
    let runs_sql = format!(
        "SELECT r.id, r.kind, r.state, r.title, r.provider, r.model, r.input_text, r.output_text, \
         r.error, r.summary, r.parent_run_id, r.trace_id, r.created_at, r.started_at, \
         r.completed_at FROM runtime_runs r \
         WHERE r.conversation_id = ?1 AND {in_range} ORDER BY r.created_at, r.rowid"
    );
    let events_sql = format!(
        "SELECT e.run_id, e.event_type, e.state, e.tool_name, e.message, e.reason, e.created_at \
         FROM runtime_run_events e JOIN runtime_runs r ON r.id = e.run_id \
         WHERE r.conversation_id = ?1 AND {in_range} ORDER BY e.created_at, e.rowid"
    );
    let (run_rows, event_rows) = tokio::try_join!(
        sqlx::query(&runs_sql)
            .bind(chat)
            .bind(&filter.since)
            .bind(&filter.until)
            .fetch_all(pool),
        sqlx::query(&events_sql)
            .bind(chat)
            .bind(&filter.since)
            .bind(&filter.until)
            .fetch_all(pool),
    )?;
    let mut events: HashMap<String, Vec<EventOut>> = HashMap::new();
    for row in event_rows {
        events
            .entry(row.try_get("run_id")?)
            .or_default()
            .push(EventOut {
                event_type: row.try_get("event_type")?,
                state: row.try_get("state")?,
                tool: row.try_get("tool_name")?,
                message: row.try_get("message")?,
                reason: row.try_get("reason")?,
                created_at: row.try_get("created_at")?,
            });
    }
    run_rows
        .into_iter()
        .map(|row| {
            let id: String = row.try_get("id")?;
            Ok(RunOut {
                events: events.remove(&id).unwrap_or_default(),
                id,
                kind: row.try_get("kind")?,
                state: row.try_get("state")?,
                title: row.try_get("title")?,
                provider: row.try_get("provider")?,
                model: row.try_get("model")?,
                input: row.try_get("input_text")?,
                output: row.try_get("output_text")?,
                error: row.try_get("error")?,
                summary: row.try_get("summary")?,
                parent_run_id: row.try_get("parent_run_id")?,
                trace_id: row.try_get("trace_id")?,
                created_at: row.try_get("created_at")?,
                started_at: row.try_get("started_at")?,
                completed_at: row.try_get("completed_at")?,
            })
        })
        .collect()
}

async fn tool_calls(pool: &SqlitePool, chat: &str, filter: &Filter) -> Result<Vec<ToolCallOut>> {
    let sql = format!(
        "SELECT tool_call_id, tool_name, agent_id, provider, model, status, failure_kind, \
         failure_code, duration_ms, repeat_count, arguments_excerpt, result_excerpt, \
         judge_status, relevance, arguments_alignment, usefulness, judge_model, trace_id, \
         created_at, completed_at FROM tool_invocations \
         WHERE conversation_id = ?1 AND {} ORDER BY created_at, rowid",
        in_range("created_at", 2)
    );
    let rows = sqlx::query(&sql)
        .bind(chat)
        .bind(&filter.since)
        .bind(&filter.until)
        .fetch_all(pool)
        .await?;
    rows.into_iter()
        .map(|row| {
            Ok(ToolCallOut {
                tool_call_id: row.try_get("tool_call_id")?,
                tool: row.try_get("tool_name")?,
                bot_id: row.try_get("agent_id")?,
                provider: row.try_get("provider")?,
                model: row.try_get("model")?,
                status: row.try_get("status")?,
                failure_kind: row.try_get("failure_kind")?,
                failure_code: row.try_get("failure_code")?,
                duration_ms: row.try_get("duration_ms")?,
                repeat_count: row.try_get("repeat_count")?,
                arguments_excerpt: row.try_get("arguments_excerpt")?,
                result_excerpt: row.try_get("result_excerpt")?,
                judge: JudgeOut {
                    status: row.try_get("judge_status")?,
                    relevance: row.try_get("relevance")?,
                    arguments_alignment: row.try_get("arguments_alignment")?,
                    usefulness: row.try_get("usefulness")?,
                    model: row.try_get("judge_model")?,
                },
                trace_id: row.try_get("trace_id")?,
                created_at: row.try_get("created_at")?,
                completed_at: row.try_get("completed_at")?,
            })
        })
        .collect()
}

#[cfg(test)]
#[path = "chat_export_tests.rs"]
mod tests;
