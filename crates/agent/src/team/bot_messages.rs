//! Messages a bot sends the user while its run is live (`send_user`), shown in the chat the
//! run belongs to.

use std::borrow::Cow;

use chrono::Utc;
use sqlx::SqlitePool;
use uuid::Uuid;

use rushdino_common::{
    error::RefusalKind,
    rich_content::{render_blocks_as_plain_text, RichContentBlock},
    AppError, Result, RichContent,
};

use crate::{caller::TurnAuthority, tool_contract::ToolContext};

/// The most characters one message may hold.
pub(crate) const MAX_CHARS: usize = 20_000;

pub(crate) fn final_notification_id(run: &str) -> String {
    format!("send_user:{run}:final")
}

pub(crate) struct SentMessage {
    pub id: String,
    pub conversation_id: String,
    /// The message as published: the trimmed text, plus source links on a final answer.
    pub content: RichContent,
}

/// Publishes `text` in the chat of `ctx`'s run; a routine run publishes in the chat that set
/// it up. Refused in background, delegated and provisional routine turns, which have no user
/// to read it, and once the run has ended or been aborted. A final answer cites the sources
/// the run read.
pub(crate) async fn send(
    pool: &SqlitePool,
    ctx: &ToolContext,
    text: &str,
    ui_widget: Option<RichContentBlock>,
    attachments: &[crate::tools::send_attachments::Attachment],
    home: Option<&std::path::Path>,
    is_final: bool,
) -> Result<SentMessage> {
    if crate::agent_loops::is_provisional_context(ctx) {
        return Err(not_available(
            "a routine run returns its final result instead",
        ));
    }
    let text = text.trim();
    if (text.is_empty() && ui_widget.is_none() && attachments.is_empty())
        || text.chars().count() > MAX_CHARS
    {
        return Err(AppError::Validation(format!(
            "provide text, ui or attachments (up to {MAX_CHARS} characters)"
        )));
    }
    if ctx.turn == TurnAuthority::Background || ctx.delegation_depth != 0 {
        return Err(not_available(
            "a background or delegated turn has no user to read it",
        ));
    }
    let routine_run = ctx
        .conversation_id
        .as_deref()
        .is_some_and(|id| id.starts_with("routine:"));
    let conversation_id = ctx
        .root_chat
        .as_ref()
        .filter(|_| routine_run)
        .map(|root| root.conversation_id.as_str())
        .or(ctx.conversation_id.as_deref())
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| not_available("this turn has no conversation"))?;
    let run_id = ctx
        .run_id
        .as_deref()
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| not_available("this turn has no active run"))?;
    // A stable id lets Board admission check this claim under its own writer lock.
    let id = if is_final {
        final_notification_id(run_id)
    } else {
        format!("send_user:{run_id}:{}", Uuid::new_v4())
    };
    let mut body = text.to_owned();
    crate::tools::send_attachments::append(pool, ctx, home, attachments, &mut body).await?;
    let text = body.as_str();
    let mut content = RichContent::from_markdown(text);
    let mut notification = Cow::Borrowed(text);
    if is_final {
        if let Some(links) = ctx.source_reads.cite(&mut content) {
            // Notification delivery reconciles by reparsing the exact published Markdown.
            // An unfinished fence can absorb the footer. The rendered fallback closes it.
            let markdown = format!("{text}\n\n{links}");
            let mut parsed = RichContent::from_markdown(&markdown);
            notification = if ctx.source_reads.cite(&mut parsed).is_none() {
                Cow::Owned(markdown)
            } else {
                Cow::Owned(content.fallback_text)
            };
            content = RichContent::from_markdown(notification.as_ref());
        }
    }
    if !attachments.is_empty() {
        // Preserve openable links in plain-text mirrors, including peer inbox replies.
        content.fallback_text = notification.to_string();
    }
    if let Some(widget) = ui_widget {
        let summary = render_blocks_as_plain_text(std::slice::from_ref(&widget));
        if content.fallback_text.trim().is_empty() {
            content.fallback_text = summary;
        }
        content.blocks.push(widget);
    }
    // The channel outbox matches a notification against the run's plain-text final reply.
    let published = if notification.trim().is_empty()
        || crate::channel_turn::channel_of_conversation(conversation_id).is_some()
    {
        content.fallback_text.as_str()
    } else {
        notification.as_ref()
    };
    content.validate()?;
    let serialized_rich = content
        .blocks
        .iter()
        .any(|b| matches!(b, RichContentBlock::UiWidget { .. }))
        .then(|| serde_json::to_string(&content))
        .transpose()
        .map_err(|err| AppError::Validation(err.to_string()))?;
    let now = Utc::now().to_rfc3339();
    let inserted = sqlx::query(
        "INSERT INTO user_notifications(id,conversation_id,run_id,kind,text,created_at,rich_content) \
         SELECT ?,?,?,'progress',?,?,? WHERE EXISTS(SELECT 1 FROM runtime_runs WHERE id=? \
         AND abort_requested=0 AND state NOT IN ('completed','failed','aborted')) \
         AND (?=0 OR EXISTS(SELECT 1 FROM conversations WHERE id=? AND owner_id='local' \
         AND source IN ('desktop','session','desktop_peer') AND archived_at IS NULL))
         AND NOT EXISTS (SELECT 1 FROM user_notifications WHERE id=?)
         AND (?=0 OR NOT EXISTS(SELECT 1 FROM tasks WHERE admission_run_id=? OR coordinator_run_id=?))",
    )
    .bind(&id)
    .bind(conversation_id)
    .bind(run_id)
    .bind(published)
    .bind(&now)
    .bind(&serialized_rich)
    .bind(run_id)
    .bind(routine_run && ctx.root_chat.is_some())
    .bind(conversation_id)
    .bind(final_notification_id(run_id)).bind(is_final).bind(run_id).bind(run_id)
    .execute(pool)
    .await?;
    if inserted.rows_affected() == 0 {
        return Err(AppError::Refused {
            kind: RefusalKind::Conflict,
            code: "run_ended",
            message: "the run ended before the message was published".into(),
        });
    }
    if !is_final && ctx.desktop_turn {
        if let Some(op_chat) = ctx
            .operator_chat_id
            .as_deref()
            .filter(|chat_id| chat_id.starts_with("desktop-peer:"))
        {
            sqlx::query(
                "INSERT OR IGNORE INTO bot_messages(\
                    id, from_agent, to_agent, content, rich_content, read, state, created_at, \
                    mission_id, root_chat_conversation_id, root_run_id, kind\
                ) VALUES (?, ?, ?, ?, ?, 1, 'processed', ?, ?, ?, ?, 'progress')",
            )
            .bind(&id)
            .bind(&ctx.actor_id)
            .bind(crate::team_ops::OPERATOR_ID)
            .bind(published)
            .bind(serialized_rich)
            .bind(&now)
            .bind(ctx.mission_id.as_deref())
            .bind(op_chat)
            .bind(ctx.root_run_id.as_deref())
            .execute(pool)
            .await?;
        }
    }
    Ok(SentMessage {
        id,
        conversation_id: conversation_id.to_owned(),
        content,
    })
}

fn not_available(why: &str) -> AppError {
    AppError::forbidden(
        "send_user_not_available",
        format!("send_user is not available: {why}"),
    )
}
