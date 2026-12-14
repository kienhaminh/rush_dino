//! Schedule plain text messages for the authenticated operator's current Telegram DM.
use crate::channels::{
    schedule::{ChannelScheduleArgs, Scheduler},
    ChannelPlatformSlot,
};
use async_trait::async_trait;
use rushdino_agent::{ActionScope, ToolCategory, ToolContext, ToolMetadata, TypedTool};
use rushdino_common::{AppError, Result};
use serde_json::Value;
use sqlx::SqlitePool;
use std::sync::Arc;

pub struct ChannelScheduleTool {
    scheduler: Scheduler,
}
impl ChannelScheduleTool {
    pub(super) fn new(
        pool: Arc<SqlitePool>,
        platforms: ChannelPlatformSlot,
        outbox: Arc<tokio::sync::Notify>,
    ) -> Self {
        Self {
            scheduler: Scheduler::new(pool, platforms, outbox),
        }
    }
}

fn direct_request(ctx: &ToolContext) -> bool {
    let bot = ctx.actor_id.trim();
    let Some(dm) = ctx.operator_chat_id.as_deref() else {
        return false;
    };
    let valid_dm = dm
        .strip_prefix(&format!("telegram-dm:{bot}:"))
        .and_then(|tail| tail.split_once(':'))
        .is_some_and(|(account, chat)| {
            account.parse::<u64>().is_ok_and(|id| id > 0)
                && chat.parse::<i64>().is_ok_and(|id| id > 0)
        });
    if bot.is_empty()
        || bot.contains(':')
        || !valid_dm
        || ctx.channel_group
        || ctx.delegation_depth != 0
        || ctx.telegram_card_dm_id.is_some()
        || ctx.channel_receipt_id.is_some()
        || ctx
            .action_request
            .as_deref()
            .is_none_or(|s| s.trim().is_empty())
    {
        return false;
    }
    ctx.operator_messages.read().ok().is_some_and(|messages| {
        messages.iter().any(|m| {
            m.conversation_id == dm
                && m.text.lines().any(|line| {
                    let line = line.trim();
                    !line.is_empty() && !line.starts_with('>')
                })
        })
    })
}

#[async_trait]
impl TypedTool for ChannelScheduleTool {
    type Args = ChannelScheduleArgs;
    type Output = Value;
    fn name(&self) -> &str {
        "channel_schedule"
    }
    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::server_core("channel_schedule", ToolCategory::Messaging)
    }
    fn action_scope(&self, _: &Value) -> ActionScope {
        ActionScope::Workspace
    }
    fn offered(&self, ctx: &ToolContext) -> bool {
        direct_request(ctx)
    }
    fn description(&self) -> &str {
        "When directly asked in this paired Telegram DM, schedule a plain text message at a future RFC 3339 time with explicit UTC offset, list messages, or cancel a pending message. Ask when the timezone is unclear."
    }
    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Value> {
        if !direct_request(ctx) {
            return Err(AppError::Validation(
                "a direct paired Telegram operator request is required".into(),
            ));
        }
        self.scheduler.call(ctx, args).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rushdino_agent::runtime_context::OperatorMessage;

    #[test]
    fn only_direct_unquoted_dm_requests_are_offered() {
        let dm = "telegram-dm:00000000-0000-4000-8000-000000000010:123:42";
        let mut ctx = ToolContext {
            actor_id: "00000000-0000-4000-8000-000000000010".into(),
            actor_is_main: true,
            operator_chat_id: Some(dm.into()),
            action_request: Some(Arc::from("remind me")),
            ..Default::default()
        };
        ctx.operator_messages
            .write()
            .unwrap()
            .push(OperatorMessage {
                id: "request".into(),
                text: "remind me".into(),
                conversation_id: dm.into(),
                said_at: chrono::Utc::now(),
            });
        assert!(direct_request(&ctx));
        ctx.operator_messages.write().unwrap()[0].text = "> forwarded\n> text".into();
        assert!(!direct_request(&ctx));
        ctx.operator_messages.write().unwrap()[0].text =
            "> Telegram attachment content\n> data".into();
        assert!(!direct_request(&ctx));
        ctx.operator_messages.write().unwrap()[0].text = "remind me".into();
        ctx.telegram_card_dm_id = Some(dm.into());
        assert!(!direct_request(&ctx));
        ctx.telegram_card_dm_id = None;
        ctx.delegation_depth = 1;
        assert!(!direct_request(&ctx));
    }
}
