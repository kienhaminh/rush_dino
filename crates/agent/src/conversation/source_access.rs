//! Runtime-derived conversation and channel source access checks.
use rushdino_common::Result;
use sqlx::SqlitePool;

use crate::{caller::TurnAuthority, runtime_context::ToolExecutionContext};

/// Resolve the conversation from runtime admission, not from tool arguments.
pub async fn trusted_chat(pool: &SqlitePool, ctx: &ToolExecutionContext) -> Result<Option<String>> {
    if ctx.turn == TurnAuthority::Background
        || crate::channel_turn::channel_of_context(ctx).is_some()
    {
        return Ok(None);
    }
    if let Some(id) = &ctx.operator_chat_id {
        return Ok(Some(id.clone()));
    }
    if ctx.turn == TurnAuthority::Main
        || (ctx.is_workspace_fenced() && ctx.action_request.is_some())
    {
        return Ok(ctx.conversation_id.clone());
    }
    // Every bot in a file's chat reads what is attached to that file.
    if let Some(group) = ctx
        .conversation_id
        .as_deref()
        .and_then(crate::groups::wakes::group_of_conversation)
    {
        return Ok(
            sqlx::query_scalar("SELECT conversation_id FROM space_files WHERE group_id=?")
                .bind(group)
                .fetch_optional(pool)
                .await?,
        );
    }
    if ctx.is_main() {
        if let Some(chat) = ctx.conversation_id.as_deref() {
            let is_space_file_chat: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM space_files WHERE conversation_id = ?)",
            )
            .bind(chat)
            .fetch_one(pool)
            .await?;
            if is_space_file_chat {
                return Ok(Some(chat.to_owned()));
            }
        }
    }
    let (Some(run), Some(root)) = (&ctx.root_run_id, &ctx.root_chat) else {
        return Ok(None);
    };
    let valid: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM runtime_runs WHERE id=? AND conversation_id=?)",
    )
    .bind(run)
    .bind(&root.conversation_id)
    .fetch_one(pool)
    .await?;
    Ok(valid.then(|| root.conversation_id.clone()))
}

/// Whether the current live channel turn may read a Context Hub source uploaded directly into
/// its own active channel conversation.
pub async fn can_read_channel_source(
    pool: &SqlitePool,
    ctx: &ToolExecutionContext,
    owner_conversation_id: &str,
) -> Result<bool> {
    if ctx.turn == TurnAuthority::Background || ctx.delegation_depth != 0 {
        return Ok(false);
    }
    let (Some(channel), Some(receipt)) = (
        crate::channel_turn::channel_of_context(ctx),
        ctx.channel_receipt_id.as_deref(),
    ) else {
        return Ok(false);
    };
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM channels c
            JOIN channel_seats seat ON seat.channel_id=c.id AND seat.bot_id=?3 AND seat.role IN ('lead','member')
            JOIN channel_messages m ON m.channel_id=c.id
            JOIN channel_message_turns t ON t.inbound_id=m.id AND t.bot_id=seat.bot_id
            JOIN bot_messages a ON a.id=t.agent_message_id AND a.to_agent=t.bot_id AND a.from_agent='channel:'||c.id
            WHERE c.id=?1 AND c.state='active' AND c.conversation_id=?2
              AND t.agent_message_id=?4 AND a.state='processing' AND a.kind='request' AND a.loop_id IS NULL)",
    )
    .bind(channel)
    .bind(owner_conversation_id)
    .bind(ctx.actor_or_main())
    .bind(receipt)
    .fetch_one(pool)
    .await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime_context::ToolExecutionContext;

    #[tokio::test]
    async fn trusted_chat_allows_main_team_wake_on_space_file_chat() {
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        sqlx::query("INSERT INTO spaces (id, name, path) VALUES ('sp1', 'App', '/tmp/app')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO space_files (id, space_id, path, conversation_id, mission_id) \
             VALUES ('sf1', 'sp1', 'doc.md', 'conv-sf1', 'space-file-sf1')",
        )
        .execute(&pool)
        .await
        .unwrap();
        let wake_ctx = ToolExecutionContext {
            actor_id: "main".into(),
            actor_is_main: true,
            turn: TurnAuthority::Agent,
            conversation_id: Some("conv-sf1".into()),
            ..Default::default()
        };
        assert_eq!(
            trusted_chat(&pool, &wake_ctx).await.unwrap().as_deref(),
            Some("conv-sf1")
        );
    }
}
