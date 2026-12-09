//! The operator's review of a channel: what the bots did, what was started from it and what needs
//! the operator, and who wrote there (docs/features/channels.md#review). Everything is assembled
//! from stored events; nothing here calls a model.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, NaiveDateTime, SecondsFormat, Utc};
use serde::Serialize;
use sqlx::{Row, SqlitePool};

use rushdino_agent::channel_turn::{channel_conversation_id, channel_of_conversation};
use rushdino_common::{AppError, Result};

use super::platform::ChannelPlatformRegistry;
use crate::attention_service::{attention_message_cutoff, ATTENTION_MESSAGE_KINDS_SQL};

const NEEDS_YOU_TITLE_CHARS: usize = 140;

/// One thing a bot did in or for a channel; shown as the bot's name, then `text`, then the time.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelActivityItem {
    pub id: String,
    /// `reply`, `post`, `ask`, `answer` or `task`.
    pub kind: &'static str,
    pub bot_id: String,
    pub bot_name: String,
    /// A server-written sentence that follows the bot's name; never message text.
    pub text: String,
    pub peer_bot_id: Option<String>,
    pub peer_bot_name: Option<String>,
    /// The title of a task the bot started, written by a bot in an untrusted turn.
    pub task_title: Option<String>,
    pub failed: bool,
    pub error_code: Option<&'static str>,
    /// A fixed, readable label for a failure; never the raw error.
    pub error: Option<&'static str>,
    pub at: String,
}

/// A board task started from a channel, or something from it that needs the operator.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelWorkItem {
    pub id: String,
    /// `task`, `question`, `blocker` or `review_request`.
    pub kind: String,
    pub title: String,
    /// The assignee of a task, or the bot asking.
    pub bot_id: Option<String>,
    pub bot_name: Option<String>,
    /// The task's board status, or `needs_you`.
    pub status: String,
    pub needs_you: bool,
    pub task_id: Option<String>,
    /// The pending input request the operator answers, for a question asked of them directly.
    pub request_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// A person who wrote in a channel, or the operator.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelPersonView {
    pub platform: String,
    pub platform_user_id: String,
    pub display_name: String,
    pub username: Option<String>,
    /// `operator`, `staff`, `customer` or `blocked`; platform-wide.
    pub role: String,
    pub is_operator: bool,
    /// Incoming messages from this person in this channel.
    pub message_count: i64,
    pub last_message_at: Option<String>,
}

/// A question a bot asked the operator that is still waiting.
pub(crate) struct PendingQuestion {
    pub request_id: String,
    pub conversation_id: String,
    pub title: String,
    pub created_at: String,
}

/// A failure as a fixed code and label the operator can read. Raw platform or provider text never
/// reaches the label, so an unknown error reads only "Something went wrong".
pub(crate) fn friendly_error(raw: &str) -> (&'static str, &'static str) {
    let lower = raw.to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|needle| lower.contains(needle));
    if lower.starts_with("output filter ") {
        ("output_filter", "Blocked by the output filter")
    } else if has(&["rate limit", "rate_limit", "too many requests", "429"]) {
        ("rate_limited", "Too many requests")
    } else if has(&["rejected the bot token"]) {
        ("account_rejected", "The bot's account was rejected")
    } else if has(&["provider rejected", "unauthorized", "invalid_api_key"]) {
        ("provider_refused", "The model provider refused the request")
    } else if has(&["error 403", "http 403", "forbidden"]) {
        ("not_allowed", "The bot isn't allowed to post there")
    } else if has(&["error 400", "http 400"]) {
        ("message_refused", "The platform refused the message")
    } else if has(&[" 500", " 502", " 503", " 504", "unavailable"]) {
        ("unavailable", "The service was unavailable")
    } else if has(&[
        "connection failed",
        "request failed",
        "connect_failed",
        "network",
    ]) {
        ("unreachable", "Couldn't reach the service")
    } else if has(&["timeout", "timed out", "stream_stalled"]) {
        ("timed_out", "Timed out")
    } else if has(&["channel is "]) {
        ("chat_inactive", "The chat isn't active")
    } else if has(&["no longer exists"]) {
        ("bot_removed", "The bot was removed")
    } else if has(&[
        "has no telegram account",
        "no adapter for platform",
        "has no account",
    ]) {
        ("no_account", "The bot has no account here")
    } else if has(&["interrupted"]) {
        ("interrupted", "Interrupted before it was confirmed")
    } else if has(&["budget"]) {
        ("budget", "Spend budget reached")
    } else if has(&["stop a loop", "runaway", "hops"]) {
        ("loop_stopped", "Stopped to avoid a loop")
    } else if has(&["tool-call limit", "same tool call"]) {
        ("work_limit", "Hit the limit for one turn")
    } else if has(&["paused"]) {
        ("paused", "The bot is paused")
    } else {
        ("failed", "Something went wrong")
    }
}

/// The instant a stored timestamp names; stored rows mix RFC 3339 styles and precision.
fn instant(raw: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(raw)
        .map(|at| at.with_timezone(&Utc))
        .or_else(|_| {
            NaiveDateTime::parse_from_str(raw, "%Y-%m-%d %H:%M:%S%.f").map(|at| at.and_utc())
        })
        .unwrap_or(DateTime::<Utc>::MIN_UTC)
}

fn stamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// One stored text on one line, cut to `max` characters.
pub(crate) fn one_line(text: &str, max: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= max {
        line
    } else {
        let mut cut: String = line.chars().take(max.saturating_sub(1)).collect();
        cut.push('…');
        cut
    }
}

async fn bot_names(pool: &SqlitePool) -> Result<HashMap<String, String>> {
    let rows = sqlx::query("SELECT id, display_name FROM bots")
        .fetch_all(pool)
        .await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let id: String = row.get("id");
            let name: Option<String> = row.get("display_name");
            let name = name
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| id.clone());
            (id, name)
        })
        .collect())
}

fn name_of(names: &HashMap<String, String>, bot_id: &str) -> String {
    names
        .get(bot_id)
        .cloned()
        .unwrap_or_else(|| bot_id.to_owned())
}

async fn require_channel(pool: &SqlitePool, channel_id: &str) -> Result<String> {
    sqlx::query_scalar("SELECT platform FROM channels WHERE id = ?1")
        .bind(channel_id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("channel '{channel_id}' not found")))
}

fn ask_sentence(kind: &str, peer: &str) -> String {
    match kind {
        "question" => format!("asked {peer} a question"),
        "handoff" => format!("handed work to {peer}"),
        "review_request" => format!("asked {peer} for a review"),
        "blocker" => format!("told {peer} it is blocked"),
        "deliverable" => format!("sent {peer} a result"),
        _ => format!("asked {peer} for help"),
    }
}

/// What the bots did in or for a channel, newest first: replies and posts sent or failed, asks
/// and answers between bots rooted at the channel, and board tasks started from it.
pub(crate) async fn channel_activity(
    pool: &SqlitePool,
    channel_id: &str,
    limit: i64,
) -> Result<Vec<ChannelActivityItem>> {
    require_channel(pool, channel_id).await?;
    let limit = limit.clamp(1, 200);
    let names = bot_names(pool).await?;
    let mut items: Vec<(DateTime<Utc>, ChannelActivityItem)> = Vec::new();

    // Outgoing messages that settled. `pending` rows (a retry included) and `skipped` ones
    // (nothing to say) are not activity.
    let outgoing = sqlx::query(
        "SELECT id, bot_id, state, error, source_ref, updated_at FROM channel_messages \
         WHERE channel_id = ?1 AND direction = 'out' AND state IN ('sent', 'failed') \
         ORDER BY created_at DESC LIMIT ?2",
    )
    .bind(channel_id)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    for row in outgoing {
        let bot_id: Option<String> = row.get("bot_id");
        let failed = row.get::<String, _>("state") == "failed";
        let posted = row
            .get::<Option<String>, _>("source_ref")
            .is_some_and(|source| source.starts_with("tool:"));
        let (kind, text) = match (posted, failed) {
            (false, false) => ("reply", "replied in the chat"),
            (false, true) => ("reply", "couldn't send a reply"),
            (true, false) => ("post", "posted a message in the chat"),
            (true, true) => ("post", "couldn't post a message"),
        };
        let error = failed
            .then(|| friendly_error(&row.get::<Option<String>, _>("error").unwrap_or_default()));
        let at = instant(&row.get::<String, _>("updated_at"));
        items.push((
            at,
            ChannelActivityItem {
                id: format!("out:{}", row.get::<String, _>("id")),
                kind,
                bot_name: bot_id
                    .as_deref()
                    .map(|id| name_of(&names, id))
                    .unwrap_or_else(|| "A removed bot".to_owned()),
                bot_id: bot_id.unwrap_or_default(),
                text: text.to_owned(),
                peer_bot_id: None,
                peer_bot_name: None,
                task_title: None,
                failed,
                error_code: error.map(|(code, _)| code),
                error: error.map(|(_, label)| label),
                at: stamp(at),
            },
        ));
    }

    // Messages between bots for this chat. The inbound message and the final answer to the chat
    // (`channel:<id>`) are covered by the outgoing rows above.
    let peer = sqlx::query(
        "SELECT id, from_agent, to_agent, kind, state, failure_reason, reply_to_message_id, created_at \
         FROM agent_messages \
         WHERE root_chat_conversation_id = ?1 \
           AND from_agent NOT LIKE 'channel:%' AND to_agent NOT LIKE 'channel:%' \
         ORDER BY created_at DESC LIMIT ?2",
    )
    .bind(channel_conversation_id(channel_id))
    .bind(limit)
    .fetch_all(pool)
    .await?;
    for row in peer {
        let from: String = row.get("from_agent");
        let to: String = row.get("to_agent");
        let peer_name = name_of(&names, &to);
        let answered = row
            .get::<Option<String>, _>("reply_to_message_id")
            .is_some();
        let (kind, text) = if answered {
            ("answer", format!("answered {peer_name}"))
        } else {
            (
                "ask",
                ask_sentence(&row.get::<String, _>("kind"), &peer_name),
            )
        };
        let failed = row.get::<String, _>("state") == "failed";
        let error = failed.then(|| {
            friendly_error(
                &row.get::<Option<String>, _>("failure_reason")
                    .unwrap_or_default(),
            )
        });
        let at = instant(&row.get::<String, _>("created_at"));
        items.push((
            at,
            ChannelActivityItem {
                id: format!("peer:{}", row.get::<String, _>("id")),
                kind,
                bot_name: name_of(&names, &from),
                bot_id: from,
                text,
                peer_bot_id: Some(to),
                peer_bot_name: Some(peer_name),
                task_title: None,
                failed,
                error_code: error.map(|(code, _)| code),
                error: error.map(|(_, label)| label),
                at: stamp(at),
            },
        ));
    }

    let tasks = sqlx::query(
        "SELECT id, title, created_by, assigned_agent, created_at FROM bot_tasks \
         WHERE origin_channel_id = ?1 ORDER BY created_at DESC LIMIT ?2",
    )
    .bind(channel_id)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    for row in tasks {
        let by: String = row.get("created_by");
        let assignee = row
            .get::<Option<String>, _>("assigned_agent")
            .filter(|assignee| *assignee != by);
        let peer_name = assignee.as_deref().map(|id| name_of(&names, id));
        let at = instant(&row.get::<String, _>("created_at"));
        items.push((
            at,
            ChannelActivityItem {
                id: format!("task:{}", row.get::<String, _>("id")),
                kind: "task",
                bot_name: name_of(&names, &by),
                bot_id: by,
                text: match &peer_name {
                    Some(peer) => format!("started a task for {peer}"),
                    None => "started a task".to_owned(),
                },
                peer_bot_id: assignee,
                peer_bot_name: peer_name,
                task_title: Some(one_line(&row.get::<String, _>("title"), 200)),
                failed: false,
                error_code: None,
                error: None,
                at: stamp(at),
            },
        ));
    }

    items.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.id.cmp(&a.1.id)));
    items.truncate(usize::try_from(limit).unwrap_or(200));
    Ok(items.into_iter().map(|(_, item)| item).collect())
}

/// The bot whose turn a channel conversation belongs to: a teammate's lane, else Main.
fn bot_of_conversation(conversation: &str) -> String {
    conversation
        .strip_prefix("inbox-")
        .and_then(|lane| lane.split_once('@'))
        .map(|(bot, _)| bot.to_owned())
        .unwrap_or_else(|| rushdino_agent::agent_manager::MAIN_BOT_ID.to_owned())
}

/// Tasks started from a channel and what from it needs the operator, the latter first.
///
/// Needs you: a question, blocker or review request between bots rooted at the channel, under the
/// Attention List's rule, and any question a bot asked the operator from one of the channel's turns
/// that is still unanswered.
pub(crate) async fn channel_work(
    pool: &SqlitePool,
    channel_id: &str,
    pending_questions: &[PendingQuestion],
    now: DateTime<Utc>,
) -> Result<Vec<ChannelWorkItem>> {
    require_channel(pool, channel_id).await?;
    let names = bot_names(pool).await?;
    let mut needs_you: Vec<(DateTime<Utc>, ChannelWorkItem)> = Vec::new();

    for question in pending_questions
        .iter()
        .filter(|question| channel_of_conversation(&question.conversation_id) == Some(channel_id))
    {
        let bot = bot_of_conversation(&question.conversation_id);
        let at = instant(&question.created_at);
        needs_you.push((
            at,
            ChannelWorkItem {
                id: format!("input:{}", question.request_id),
                kind: "question".to_owned(),
                title: one_line(&question.title, NEEDS_YOU_TITLE_CHARS),
                bot_name: Some(name_of(&names, &bot)),
                bot_id: Some(bot),
                status: "needs_you".to_owned(),
                needs_you: true,
                task_id: None,
                request_id: Some(question.request_id.clone()),
                created_at: stamp(at),
                updated_at: stamp(at),
            },
        ));
    }

    let rows = sqlx::query(&format!(
        "SELECT id, from_agent, kind, content, created_at FROM agent_messages \
         WHERE root_chat_conversation_id = ?1 AND kind IN {ATTENTION_MESSAGE_KINDS_SQL} \
           AND (state = 'pending' OR created_at >= ?2) \
         ORDER BY created_at DESC LIMIT 50"
    ))
    .bind(channel_conversation_id(channel_id))
    .bind(attention_message_cutoff(now))
    .fetch_all(pool)
    .await?;
    for row in rows {
        let from: String = row.get("from_agent");
        let at = instant(&row.get::<String, _>("created_at"));
        let content: String = row.get("content");
        needs_you.push((
            at,
            ChannelWorkItem {
                id: format!("msg:{}", row.get::<String, _>("id")),
                kind: row.get("kind"),
                title: one_line(
                    content
                        .lines()
                        .find(|line| !line.trim().is_empty())
                        .unwrap_or(""),
                    NEEDS_YOU_TITLE_CHARS,
                ),
                bot_name: Some(name_of(&names, &from)),
                bot_id: Some(from),
                status: "needs_you".to_owned(),
                needs_you: true,
                task_id: None,
                request_id: None,
                created_at: stamp(at),
                updated_at: stamp(at),
            },
        ));
    }
    needs_you.sort_by_key(|b| std::cmp::Reverse(b.0));

    let tasks = sqlx::query(
        "SELECT id, title, status, assigned_agent, created_at, updated_at FROM bot_tasks \
         WHERE origin_channel_id = ?1 ORDER BY created_at DESC LIMIT 100",
    )
    .bind(channel_id)
    .fetch_all(pool)
    .await?;
    let mut items: Vec<ChannelWorkItem> = needs_you.into_iter().map(|(_, item)| item).collect();
    for row in tasks {
        let id: String = row.get("id");
        let assignee: Option<String> = row.get("assigned_agent");
        items.push(ChannelWorkItem {
            id: format!("task:{id}"),
            kind: "task".to_owned(),
            title: one_line(&row.get::<String, _>("title"), 200),
            bot_name: assignee.as_deref().map(|bot| name_of(&names, bot)),
            bot_id: assignee,
            status: row.get("status"),
            needs_you: false,
            task_id: Some(id),
            request_id: None,
            created_at: stamp(instant(&row.get::<String, _>("created_at"))),
            updated_at: stamp(instant(&row.get::<String, _>("updated_at"))),
        });
    }
    Ok(items)
}

/// The operator's user ids on `platform`, recognised from pairing.
pub(crate) async fn platform_operator_ids(
    pool: &SqlitePool,
    platforms: Option<&ChannelPlatformRegistry>,
    platform: &str,
) -> Result<HashSet<String>> {
    match platforms.and_then(|registry| registry.get(platform)) {
        Some(adapter) => adapter.operator_user_ids(pool).await,
        None => Ok(HashSet::new()),
    }
}

/// The operator's user ids on a channel's platform.
pub(crate) async fn channel_operator_ids(
    pool: &SqlitePool,
    platforms: Option<&ChannelPlatformRegistry>,
    channel_id: &str,
) -> Result<HashSet<String>> {
    let platform = require_channel(pool, channel_id).await?;
    platform_operator_ids(pool, platforms, &platform).await
}

/// The operator first, then everyone who wrote in the channel, most recent first, each with
/// their platform-wide role.
pub(crate) async fn channel_people(
    pool: &SqlitePool,
    channel_id: &str,
    operator_ids: &HashSet<String>,
) -> Result<Vec<ChannelPersonView>> {
    let platform = require_channel(pool, channel_id).await?;
    let rows = sqlx::query(
        "SELECT m.sender_user_id AS user_id, COUNT(*) AS message_count, \
                MAX(m.created_at) AS last_message_at, MAX(m.sender_name) AS sender_name, \
                p.display_name, p.username, p.role \
         FROM channel_messages m \
         LEFT JOIN channel_participants p ON p.platform = ?2 AND p.platform_user_id = m.sender_user_id \
         WHERE m.channel_id = ?1 AND m.direction = 'in' AND m.sender_user_id IS NOT NULL \
         GROUP BY m.sender_user_id \
         ORDER BY last_message_at DESC",
    )
    .bind(channel_id)
    .bind(&platform)
    .fetch_all(pool)
    .await?;
    let mut operators = Vec::new();
    let mut others = Vec::new();
    let mut seen = HashSet::new();
    for row in rows {
        let user_id: String = row.get("user_id");
        let is_operator = operator_ids.contains(&user_id);
        let display_name = row
            .get::<Option<String>, _>("display_name")
            .filter(|name| !name.trim().is_empty())
            .or_else(|| row.get::<Option<String>, _>("sender_name"))
            .unwrap_or_default();
        let person = ChannelPersonView {
            platform: platform.clone(),
            display_name: one_line(&display_name, 128),
            username: row.get("username"),
            role: if is_operator {
                "operator".to_owned()
            } else {
                row.get::<Option<String>, _>("role")
                    .unwrap_or_else(|| "customer".to_owned())
            },
            is_operator,
            message_count: row.get("message_count"),
            last_message_at: row.get("last_message_at"),
            platform_user_id: user_id.clone(),
        };
        seen.insert(user_id);
        if is_operator {
            operators.push(person);
        } else {
            others.push(person);
        }
    }
    let mut missing: Vec<&String> = operator_ids.difference(&seen).collect();
    missing.sort();
    for user_id in missing {
        let known = sqlx::query(
            "SELECT display_name, username FROM channel_participants \
             WHERE platform = ?1 AND platform_user_id = ?2",
        )
        .bind(&platform)
        .bind(user_id)
        .fetch_optional(pool)
        .await?;
        operators.push(ChannelPersonView {
            platform: platform.clone(),
            platform_user_id: user_id.clone(),
            display_name: known
                .as_ref()
                .map(|row| one_line(&row.get::<String, _>("display_name"), 128))
                .unwrap_or_default(),
            username: known.and_then(|row| row.get("username")),
            role: "operator".to_owned(),
            is_operator: true,
            message_count: 0,
            last_message_at: None,
        });
    }
    operators.extend(others);
    Ok(operators)
}

#[cfg(test)]
#[path = "review_tests.rs"]
mod tests;
