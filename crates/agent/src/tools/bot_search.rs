use std::sync::Arc;

use async_trait::async_trait;
use rushdino_common::Result;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;
use sqlx::SqlitePool;

use crate::{
    agent_message_store::origin_of_conversation,
    caller::TurnAuthority,
    groups::wakes::group_of_conversation,
    tasks::{access::denied, TaskStore},
    team_ops::search_teammates,
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Args {
    query: Option<String>,
    offset: Option<usize>,
}

pub struct BotSearchTool {
    pub pool: Arc<SqlitePool>,
}

#[async_trait]
impl TypedTool for BotSearchTool {
    type Args = Args;
    type Output = Value;
    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::BOT_SEARCH;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Agents).with_concurrency_safe(true)
    }

    fn offered(&self, ctx: &ToolContext) -> bool {
        let task = ctx.is_task();
        ctx.delegation_depth == 0
            && ctx.loop_id.is_none()
            && !ctx.actor_id.is_empty()
            && ctx.telegram_card_dm_id.is_none()
            && ((!crate::channel_turn::serves_telegram(ctx)
                && !ctx
                    .operator_chat_id
                    .as_deref()
                    .is_some_and(|id| id.starts_with("telegram-dm:")))
                || ctx.channel_receipt_id.is_some()
                || ctx.operator_chat_id.as_deref().is_some_and(|id| {
                    crate::operator_chat::is_dm(ctx.actor(), id)
                        && ctx.conversation_id.as_deref() == Some(id)
                }))
            && (ctx.turn == TurnAuthority::Background) == task
    }

    async fn call(&self, ctx: &ToolContext, args: Args) -> Result<Value> {
        if !self.offered(ctx) {
            return Err(denied());
        }
        let mut channel = crate::channel_turn::channel_of_context(ctx);
        let lease;
        let group = if ctx.is_task() {
            lease = TaskStore::new(self.pool.clone()).current_lease(ctx).await?;
            if !crate::tasks::media::task_tools(&self.pool, &lease.task)
                .await?
                .contains(&Self::SPEC.name)
            {
                return Err(denied());
            }
            let origin = &lease.task.origin;
            if matches!(origin.channel.as_str(), "channel" | "telegram_dm") {
                crate::tasks::access::ensure_member(&self.pool, origin, ctx.actor()).await?;
                channel = (origin.channel == "channel").then(|| origin.conversation_id.clone());
            }
            (origin.channel == "group").then_some(origin.conversation_id.as_str())
        } else if crate::channel_turn::serves_telegram(ctx) {
            if let Some(id) = &channel {
                if !crate::action_origin::channel_request_is_from_operator(ctx, id).await {
                    return Err(denied());
                }
            }
            crate::tasks::access::external_origin(
                &self.pool,
                ctx,
                ctx.actor(),
                ctx.conversation_id.as_deref().ok_or_else(denied)?,
            )
            .await?;
            None
        } else {
            origin_of_conversation(ctx.conversation_id.as_deref())
                .and_then(group_of_conversation)
                .or_else(|| group_of_conversation(&ctx.root_chat.as_ref()?.conversation_id))
        };
        search_teammates(
            &self.pool,
            &ctx.actor_id,
            group,
            channel.as_deref(),
            args.query.as_deref().unwrap_or_default(),
            args.offset.unwrap_or_default(),
        )
        .await
    }
}

#[cfg(test)]
#[path = "bot_search_tests.rs"]
mod tests;
