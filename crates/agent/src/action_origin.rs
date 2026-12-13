//! Authenticate the origin of a channel request from persisted runtime records.

use crate::{channel_turn::channel_of_context, runtime_context::ToolExecutionContext};

/// True only for a live, directly received Telegram message from a paired operator.
/// Missing runtime state or a database error never confers authority.
pub async fn channel_request_is_from_operator(ctx: &ToolExecutionContext, channel: &str) -> bool {
    operator_channel_request(ctx, channel).await.is_some()
}

/// Only the original inbound message is evidence of the operator's intent. A channel
/// card, earlier group discussion and model-generated delegation text cannot authorize a call.
pub(crate) async fn operator_channel_request(
    ctx: &ToolExecutionContext,
    channel: &str,
) -> Option<String> {
    if ctx.delegation_depth != 0
        || ctx.actor_id.is_empty()
        || channel_of_context(ctx).as_deref() != Some(channel)
    {
        return None;
    }
    let (Some(receipt), Some(pool)) = (ctx.channel_receipt_id.as_deref(), ctx.run_pool.as_ref())
    else {
        return None;
    };
    sqlx::query_scalar::<_, String>(
        "SELECT m.text FROM channel_messages m
           JOIN channels c ON c.id=m.channel_id
           JOIN channel_seats s ON s.channel_id=c.id AND s.bot_id=?2 AND s.role IN ('lead','member')
           JOIN bots b ON b.id=s.bot_id AND (b.id='main' OR b.inbox_enabled=1)
           JOIN bot_telegram_connections conn ON conn.agent_id=b.id AND conn.enabled=1
           JOIN agent_messages a ON a.id=?1 AND a.to_agent=b.id
           WHERE c.id=?3 AND c.platform='telegram' AND c.state='active'
             AND m.direction='in' AND m.state='routed' AND m.error IS NULL AND m.indirect=0
             AND COALESCE(m.platform_message_id,'') NOT GLOB 'callback:*'
             AND a.from_agent='channel:' || c.id AND a.kind='request'
             AND a.loop_id IS NULL AND a.state='processing'
             AND (EXISTS (SELECT 1 FROM channel_message_turns t
                          WHERE t.inbound_id=m.id AND t.bot_id=b.id AND t.agent_message_id=a.id)
                  OR (m.agent_message_id=a.id AND m.bot_id=b.id AND NOT EXISTS
                      (SELECT 1 FROM channel_message_turns t WHERE t.agent_message_id=a.id)))
             AND EXISTS (SELECT 1 FROM bot_telegram_connections paired
                         WHERE paired.enabled=1 AND CAST(paired.allowed_chat_id AS TEXT)=m.sender_user_id)
             AND NOT EXISTS (SELECT 1 FROM channel_participants p
                             WHERE p.platform='telegram' AND p.platform_user_id=m.sender_user_id
                               AND p.role='blocked')
         LIMIT 1",
    )
    .bind(receipt)
    .bind(&ctx.actor_id)
    .bind(channel)
    .fetch_optional(pool.as_ref())
    .await
    .unwrap_or(None)
}

#[cfg(test)]
#[path = "action_origin_tests.rs"]
mod tests;
