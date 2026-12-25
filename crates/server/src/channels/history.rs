//! Earlier published messages of the Telegram group or topic a turn came from, for a bot seated
//! there (docs/features/channels.md). `channel_history` adapts it.

use serde::Serialize;
use sqlx::{Row, SqlitePool};

use rushdino_agent::{caller::TurnAuthority, channel_turn::channel_of_context, ToolContext};
use rushdino_common::{error::RefusalKind, AppError, Result};

const PAGE_SIZE: usize = 10;
const EXCERPT_CHARS: usize = 600;
const FULL_TEXT_CHARS: usize = 4096;
const MAX_QUERY_CHARS: usize = 128;

/// Which messages to read: a page before a message, a literal search, or one whole message.
#[derive(Default)]
pub(crate) struct HistoryQuery {
    pub before_message_id: Option<String>,
    pub query: Option<String>,
    pub message_id: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct HistoryPage {
    untrusted: bool,
    messages: Vec<HistoryMessage>,
    has_more: bool,
    before_message_id: Option<String>,
}

#[derive(Serialize)]
struct HistoryMessage {
    message_id: String,
    reply_to_message_id: Option<String>,
    visible_at: String,
    direction: String,
    sender_name: String,
    sender_id: Option<String>,
    text: String,
    truncated: bool,
}

fn message_number(raw: &str) -> Result<i64> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AppError::Validation(
            "message IDs must be positive decimal Telegram IDs".into(),
        ));
    }
    raw.parse::<i64>().ok().filter(|n| *n > 0).ok_or_else(|| {
        AppError::Validation("message IDs must be positive decimal Telegram IDs".into())
    })
}

fn refused() -> AppError {
    AppError::Refused {
        kind: RefusalKind::Forbidden,
        code: "channel_history_not_available",
        message:
            "channel history requires a current seat in an active Telegram group or topic turn"
                .into(),
    }
}

/// A page of the public dialogue, newest last; message texts and sender names are participant
/// content, marked untrusted.
pub(crate) async fn read_history(
    pool: &SqlitePool,
    ctx: &ToolContext,
    query: HistoryQuery,
) -> Result<HistoryPage> {
    if ctx.turn == TurnAuthority::Background {
        return Err(refused());
    }
    let channel_id = channel_of_context(ctx).ok_or_else(refused)?;
    if query.message_id.is_some() && (query.before_message_id.is_some() || query.query.is_some()) {
        return Err(AppError::Validation(
            "message_id cannot be combined with before_message_id or query".into(),
        ));
    }
    let before = query
        .before_message_id
        .as_deref()
        .map(message_number)
        .transpose()?;
    let exact = query
        .message_id
        .as_deref()
        .map(message_number)
        .transpose()?;
    if let Some(text) = &query.query {
        if text.trim().is_empty() || text.chars().count() > MAX_QUERY_CHARS {
            return Err(AppError::Validation(
                "query must be nonempty and at most 128 characters".into(),
            ));
        }
    }
    let allowed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM channels c JOIN channel_seats s ON s.channel_id=c.id \
         WHERE c.id=?1 AND c.platform='telegram' AND c.kind IN ('group','topic') \
         AND c.state='active' AND s.bot_id=?2)",
    )
    .bind(&channel_id)
    .bind(ctx.actor_id.trim())
    .fetch_one(pool)
    .await?;
    if !allowed {
        return Err(refused());
    }

    let lower = exact.unwrap_or(1);
    let upper = exact.or(before.map(|id| id - 1)).unwrap_or(i64::MAX);
    let text_limit = if exact.is_some() {
        FULL_TEXT_CHARS
    } else {
        EXCERPT_CHARS
    };
    // Recheck the seat in the retrieval query as it may have changed after the initial check.
    let unicode_query = query
        .query
        .as_deref()
        .filter(|q| !q.is_ascii())
        .map(str::to_lowercase);
    let rows = if let Some(q_lower) = unicode_query {
        let fetched = sqlx::query(
            "SELECT d.platform_message_id, COALESCE(d.telegram_reply_to,d.reply_to_platform_message_id) AS reply_to_platform_message_id, d.visible_at, \
             d.direction, d.speaker, d.speaker_id, substr(d.text, 1, ?5) AS text \
             FROM telegram_group_dialogue d JOIN channel_seats s ON s.channel_id=d.channel_id \
             WHERE d.channel_id=?1 AND s.bot_id=?2 AND d.message_number BETWEEN ?3 AND ?4 \
             ORDER BY d.message_number DESC, d.position DESC LIMIT 2000",
        )
        .bind(&channel_id)
        .bind(ctx.actor_id.trim())
        .bind(lower)
        .bind(upper)
        .bind(FULL_TEXT_CHARS as i64)
        .fetch_all(pool)
        .await?;
        fetched
            .into_iter()
            .filter(|row| {
                let text: String = row.get("text");
                text.to_lowercase().contains(&q_lower)
            })
            .take(PAGE_SIZE + 1)
            .collect::<Vec<_>>()
    } else {
        sqlx::query(
            "SELECT d.platform_message_id, COALESCE(d.telegram_reply_to,d.reply_to_platform_message_id) AS reply_to_platform_message_id, d.visible_at, \
             d.direction, d.speaker, d.speaker_id, substr(d.text, 1, ?7) AS text \
             FROM telegram_group_dialogue d JOIN channel_seats s ON s.channel_id=d.channel_id \
             WHERE d.channel_id=?1 AND s.bot_id=?2 AND d.message_number BETWEEN ?3 AND ?4 \
             AND (?5 IS NULL OR instr(lower(d.text), lower(?5)) > 0) \
             ORDER BY d.message_number DESC, d.position DESC LIMIT ?6",
        )
        .bind(&channel_id)
        .bind(ctx.actor_id.trim())
        .bind(lower)
        .bind(upper)
        .bind(&query.query)
        .bind((PAGE_SIZE + 1) as i64)
        .bind((text_limit + 1) as i64)
        .fetch_all(pool)
        .await?
    };
    let has_more = rows.len() > PAGE_SIZE;
    let mut messages: Vec<HistoryMessage> = rows
        .into_iter()
        .take(PAGE_SIZE)
        .map(|row| {
            let text: String = row.get("text");
            let truncated = text.chars().count() > text_limit;
            let displayed = if truncated {
                text.chars().take(text_limit).collect::<String>()
            } else {
                text
            };
            HistoryMessage {
                message_id: row.get("platform_message_id"),
                reply_to_message_id: row.get("reply_to_platform_message_id"),
                visible_at: row.get("visible_at"),
                direction: row.get("direction"),
                sender_name: row.get("speaker"),
                sender_id: row.get("speaker_id"),
                text: displayed,
                truncated,
            }
        })
        .collect();
    messages.reverse();
    let before_message_id = has_more
        .then(|| messages.first().map(|m| m.message_id.clone()))
        .flatten();
    Ok(HistoryPage {
        untrusted: true,
        messages,
        has_more,
        before_message_id,
    })
}
