use std::sync::Arc;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sqlx::SqlitePool;

use rushdino_common::{AppError, Result};

use crate::{
    agent_manager::AgentManager,
    agent_message_store::AgentMessageStore,
    bot_self::BotSelf,
    observations::ObservationStore,
    recall::{history::HistoryRecall, memory::MemoryRecall},
    team_inbox::TeamInbox,
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryAction {
    SearchMemory,
    SearchExperience,
    SearchHistory,
    ReadHistory,
    GetHistory,
    Inbox,
    ReadSelf,
    UpdateSelfNotes,
    UpdateSelfRules,
}

#[derive(Deserialize, JsonSchema)]
pub struct MemoryArgs {
    /// Recall, inbox, or self-management action to execute
    pub action: MemoryAction,
    /// Search terms (`search_memory`, `search_experience`, `search_history`)
    pub query: Option<String>,
    /// Maximum results to return
    pub limit: Option<i64>,
    /// Target conversation id (`read_history`, `get_history`)
    pub conversation_id: Option<String>,
    /// Specific message id (`get_history`)
    pub message_id: Option<String>,
    /// Turn offset (`read_history`)
    pub offset: Option<i64>,
    /// Optional source filter (`search_history`)
    pub source: Option<String>,
    /// Cursor `{createdAt, messageId, rank}` for pagination
    pub before: Option<Map<String, Value>>,
    /// Markdown text for `update_self_notes` (max 8000 chars) or `update_self_rules` (max 4000 chars)
    pub content: Option<String>,
}

/// Unified in-process recall, inbox, and self-management tool.
pub struct MemoryTool {
    pool: Arc<SqlitePool>,
    message_store: Arc<AgentMessageStore>,
    agent_manager: Arc<AgentManager>,
}

impl MemoryTool {
    pub fn new(
        pool: Arc<SqlitePool>,
        message_store: Arc<AgentMessageStore>,
        agent_manager: Arc<AgentManager>,
    ) -> Self {
        Self {
            pool,
            message_store,
            agent_manager,
        }
    }

    fn bot_self(&self) -> BotSelf {
        BotSelf::new(self.pool.clone(), self.agent_manager.clone())
    }
}

#[async_trait]
impl TypedTool for MemoryTool {
    type Args = MemoryArgs;
    type Output = String;

    fn name(&self) -> &str {
        "memory"
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin("memory", ToolCategory::Registered)
    }

    fn action_scope(&self, args: &Value) -> crate::ActionScope {
        match args.get("action").and_then(Value::as_str) {
            Some("search_experience") => crate::ActionScope::PublicOrCurrentChat,
            _ => crate::ActionScope::Workspace,
        }
    }

    fn concurrency_safe_for_args(&self, args: &Value) -> bool {
        matches!(
            args.get("action").and_then(Value::as_str),
            Some(
                "search_memory"
                    | "search_experience"
                    | "search_history"
                    | "read_history"
                    | "get_history"
                    | "inbox"
                    | "read_self"
            )
        )
    }

    fn description(&self) -> &str {
        "Find lessons from your own past conversations that you can apply in any chat (`search_experience`), \
         search long-term Memory/Observations (`search_memory`), search/read conversation history \
         (`search_history`, `read_history`, `get_history`), check your unread inbox (`inbox`), or \
         read and update your own working rules and seat notes (`read_self`, `update_self_notes`, `update_self_rules`) \
         as you learn workspace conventions or lessons."
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        match args.action {
            MemoryAction::SearchExperience => {
                let query = args
                    .query
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| AppError::Validation("query is required".to_owned()))?;
                let limit = args.limit.unwrap_or(10).clamp(1, 50) as usize;
                let lessons =
                    crate::dreaming::experience::search(&self.pool, &ctx.actor_id, &query, limit)
                        .await?;
                Ok(json!({ "lessons": lessons }).to_string())
            }
            MemoryAction::SearchMemory => {
                let mut forward = Map::new();
                if let Some(q) = args.query {
                    forward.insert("query".to_owned(), Value::String(q));
                }
                if let Some(limit) = args.limit {
                    forward.insert("maxResults".to_owned(), json!(limit));
                }
                MemoryRecall::new(ObservationStore::new(self.pool.clone()))
                    .run(ctx, Value::Object(forward))
                    .await
            }
            MemoryAction::SearchHistory | MemoryAction::ReadHistory | MemoryAction::GetHistory => {
                let mapped_action = match args.action {
                    MemoryAction::SearchHistory => "search",
                    MemoryAction::ReadHistory => "read",
                    _ => "get",
                };
                let mut forward = Map::new();
                forward.insert("action".to_owned(), Value::String(mapped_action.to_owned()));
                if let Some(q) = args.query {
                    forward.insert("query".to_owned(), Value::String(q));
                }
                if let Some(limit) = args.limit {
                    forward.insert("limit".to_owned(), json!(limit));
                }
                if let Some(cid) = args.conversation_id {
                    forward.insert("conversationId".to_owned(), Value::String(cid));
                }
                if let Some(mid) = args.message_id {
                    forward.insert("messageId".to_owned(), Value::String(mid));
                }
                if let Some(offset) = args.offset {
                    forward.insert("offset".to_owned(), json!(offset));
                }
                if let Some(source) = args.source {
                    forward.insert("source".to_owned(), Value::String(source));
                }
                if let Some(before) = args.before {
                    forward.insert("before".to_owned(), Value::Object(before));
                }
                HistoryRecall::new(self.pool.clone())
                    .run(ctx, Value::Object(forward))
                    .await
            }
            MemoryAction::Inbox => {
                TeamInbox::new(self.message_store.clone(), self.agent_manager.clone())
                    .run(ctx, json!({ "action": "check" }))
                    .await
            }
            MemoryAction::ReadSelf => {
                let view = self.bot_self().read(ctx).await?;
                Ok(json!({
                    "bot_id": view.bot_id,
                    "rules": view.rules,
                    "self_notes": view.self_notes,
                })
                .to_string())
            }
            MemoryAction::UpdateSelfNotes => {
                let (bot_id, version) = self.bot_self().update_notes(ctx, args.content).await?;
                Ok(json!({
                    "bot_id": bot_id,
                    "version": version,
                    "saved": true,
                })
                .to_string())
            }
            MemoryAction::UpdateSelfRules => {
                let bot_id = self.bot_self().update_rules(ctx, args.content).await?;
                Ok(json!({
                    "bot_id": bot_id,
                    "saved": true,
                })
                .to_string())
            }
        }
    }
}

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;
