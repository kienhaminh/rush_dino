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
            && !crate::channel_turn::serves_telegram(ctx)
            && !ctx
                .operator_chat_id
                .as_deref()
                .is_some_and(|id| id.starts_with("telegram-dm:"))
            && (ctx.turn == TurnAuthority::Background) == task
    }

    async fn call(&self, ctx: &ToolContext, args: Args) -> Result<Value> {
        if !self.offered(ctx) {
            return Err(denied());
        }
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
            (origin.channel == "group").then_some(origin.conversation_id.as_str())
        } else {
            origin_of_conversation(ctx.conversation_id.as_deref())
                .and_then(group_of_conversation)
                .or_else(|| group_of_conversation(&ctx.root_chat.as_ref()?.conversation_id))
        };
        search_teammates(
            &self.pool,
            &ctx.actor_id,
            group,
            args.query.as_deref().unwrap_or_default(),
            args.offset.unwrap_or_default(),
        )
        .await
    }
}

#[cfg(test)]
#[path = "bot_search_tests.rs"]
mod tests;
