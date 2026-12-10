//! Messages a bot sends the user while its run is live (`send_user`), shown in the chat the
//! run belongs to.

use chrono::Utc;
use sqlx::SqlitePool;
use uuid::Uuid;

use rushdino_common::{error::RefusalKind, AppError, Result};

use crate::{caller::Turn, tool_contract::ToolContext};

/// The most characters one message may hold.
pub(crate) const MAX_CHARS: usize = 20_000;

pub(crate) struct SentMessage {
    pub id: String,
    pub conversation_id: String,
    /// The text as published, trimmed.
    pub text: String,
}

/// Publishes `text` in the chat of `ctx`'s run. Refused in background and delegated turns,
/// which have no user to read it, and once the run has ended or been aborted.
pub(crate) async fn send(pool: &SqlitePool, ctx: &ToolContext, text: &str) -> Result<SentMessage> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > MAX_CHARS {
        return Err(AppError::Validation(format!(
            "text must contain 1 to {MAX_CHARS} characters"
        )));
    }
    if ctx.turn == Turn::Background || ctx.delegation_depth != 0 {
        return Err(not_available(
            "a background or delegated turn has no user to read it",
        ));
    }
    let conversation_id = ctx
        .conversation_id
        .as_deref()
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| not_available("this turn has no conversation"))?;
    let run_id = ctx
        .run_id
        .as_deref()
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| not_available("this turn has no active run"))?;
    let id = format!("send_user:{run_id}:{}", Uuid::new_v4());
    let inserted = sqlx::query(
        "INSERT INTO user_notifications(id,conversation_id,run_id,kind,text,created_at) \
         SELECT ?,?,?,'progress',?,? WHERE EXISTS(SELECT 1 FROM runtime_runs WHERE id=? \
         AND abort_requested=0 AND state NOT IN ('completed','failed','aborted'))",
    )
    .bind(&id)
    .bind(conversation_id)
    .bind(run_id)
    .bind(text)
    .bind(Utc::now().to_rfc3339())
    .bind(run_id)
    .execute(pool)
    .await?;
    if inserted.rows_affected() == 0 {
        return Err(AppError::Refused {
            kind: RefusalKind::Conflict,
            code: "run_ended",
            message: "the run ended before the message was published".into(),
        });
    }
    Ok(SentMessage {
        id,
        conversation_id: conversation_id.to_owned(),
        text: text.to_owned(),
    })
}

fn not_available(why: &str) -> AppError {
    AppError::forbidden(
        "send_user_not_available",
        format!("send_user is not available: {why}"),
    )
}
