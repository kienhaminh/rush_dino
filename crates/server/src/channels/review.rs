//! The operator's review of a channel: what the bots learned there, what was started from it and
//! what needs the operator, and who wrote there (docs/features/channels.md#review). Everything is
//! assembled from stored records; nothing here calls a model.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, NaiveDateTime, SecondsFormat, Utc};
use serde::Serialize;
use sqlx::{Row, SqlitePool};

use rushdino_agent::channel_turn::{channel_conversation_id, channel_of_conversation};
use rushdino_common::{AppError, Result};

use super::platform::ChannelPlatformRegistry;
use crate::attention_service::{attention_message_cutoff, ATTENTION_MESSAGE_KINDS_SQL};

const NEEDS_YOU_TITLE_CHARS: usize = 140;

/// A lesson a bot took from one of its exchanges in a channel (personal experience from
/// Dreaming, docs/features/memory.md).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelLesson {
    pub bot_id: String,
    pub bot_name: String,
    /// Written by the Dreamer from an exchange with people outside: plain text.
    pub lesson: String,
    /// When the bot last learned it from this channel.
    pub learned_at: String,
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

/// What the bots learned from a channel, newest first: each lesson Dreaming took from a bot's
/// exchange there, once however many exchanges taught it. An exchange is a teammate's inbox
/// turn for a message in the channel or one of Main's runs for it.
pub(crate) async fn channel_lessons(
    pool: &SqlitePool,
    channel_id: &str,
    limit: i64,
) -> Result<Vec<ChannelLesson>> {
    require_channel(pool, channel_id).await?;
    let limit = limit.clamp(1, 200);
    let names = bot_names(pool).await?;
    let rows = sqlx::query(
        "WITH exchanges AS ( \
           SELECT t.bot_id, 'inbox:' || t.agent_message_id AS request_id \
           FROM channel_messages m JOIN channel_message_turns t ON t.inbound_id = m.id \
           WHERE m.channel_id = ?1 \
           UNION \
           SELECT ?3, 'run:' || tr.run_id \
           FROM channel_messages m JOIN channel_turn_runs tr ON tr.inbound_id = m.id \
           WHERE m.channel_id = ?1 \
         ) \
         SELECT l.bot_id, l.lesson, max(p.processed_at) AS learned_at \
         FROM exchanges x \
         JOIN bot_experience_processed p ON p.bot_id = x.bot_id AND p.request_id = x.request_id \
         JOIN bot_personal_lessons l ON l.bot_id = p.bot_id AND l.lesson = p.lesson \
         GROUP BY l.bot_id, l.lesson \
         ORDER BY learned_at DESC, l.bot_id, l.lesson \
         LIMIT ?2",
    )
    .bind(channel_id)
    .bind(limit)
    .bind(rushdino_agent::agent_manager::MAIN_BOT_ID)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let bot_id: String = row.get("bot_id");
            ChannelLesson {
                bot_name: name_of(&names, &bot_id),
                bot_id,
                lesson: row.get::<String, _>("lesson").trim().to_owned(),
                learned_at: stamp(instant(&row.get::<String, _>("learned_at"))),
            }
        })
        .collect())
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
