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
    agent_task_memory::AgentTaskMemory,
    caller::Turn,
    observations::ObservationStore,
    recall::{history::HistoryRecall, memory::MemoryRecall},
    team_inbox::TeamInbox,
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

const SELF_NOTES_WRITE_MAX_CHARS: usize = 8000;
const SELF_RULES_WRITE_MAX_CHARS: usize = 4000;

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

    async fn call_self_action(&self, ctx: &ToolContext, args: MemoryArgs) -> Result<String> {
        if ctx.turn == Turn::Background {
            return Err(AppError::Validation(
                "a background session cannot read or update bot self-management state".to_owned(),
            ));
        }
        if !matches!(args.action, MemoryAction::ReadSelf)
            && crate::channel_turn::channel_of_context(ctx).is_some()
        {
            return Err(AppError::Validation(
                "a turn from an outside channel cannot change the bot's rules or seat notes"
                    .to_owned(),
            ));
        }
        let actor_id = ctx.actor_or_main().to_owned();
        match args.action {
            MemoryAction::ReadSelf => {
                let rules = self
                    .agent_manager
                    .get(&actor_id)
                    .and_then(|bot| bot.rules)
                    .unwrap_or_default();
                let self_notes = AgentTaskMemory::new(self.pool.clone())
                    .load_bot_memory(&actor_id)
                    .await
                    .unwrap_or_default();
                Ok(json!({
                    "botId": actor_id,
                    "rules": rules,
                    "selfNotes": self_notes,
                })
                .to_string())
            }
            MemoryAction::UpdateSelfNotes => {
                let content = args.content.ok_or_else(|| {
                    AppError::Validation("content is required for update_self_notes".to_owned())
                })?;
                let trimmed = content.trim();
                if trimmed.chars().count() > SELF_NOTES_WRITE_MAX_CHARS {
                    return Err(AppError::Validation(format!(
                        "self notes must be {SELF_NOTES_WRITE_MAX_CHARS} characters or fewer"
                    )));
                }
                let saved = AgentTaskMemory::new(self.pool.clone())
                    .save_bot_memory(&actor_id, trimmed, "self")
                    .await?;
                Ok(json!({
                    "botId": actor_id,
                    "version": saved.version,
                    "saved": true,
                })
                .to_string())
            }
            MemoryAction::UpdateSelfRules => {
                let content = args.content.ok_or_else(|| {
                    AppError::Validation("content is required for update_self_rules".to_owned())
                })?;
                let trimmed = content.trim();
                if trimmed.chars().count() > SELF_RULES_WRITE_MAX_CHARS {
                    return Err(AppError::Validation(format!(
                        "self rules must be {SELF_RULES_WRITE_MAX_CHARS} characters or fewer"
                    )));
                }
                self.agent_manager
                    .update_self_rules(&actor_id, trimmed)
                    .await?;
                Ok(json!({
                    "botId": actor_id,
                    "saved": true,
                })
                .to_string())
            }
            _ => unreachable!("non-self action routed to call_self_action"),
        }
    }
}

#[async_trait]
impl TypedTool for MemoryTool {
    type Args = MemoryArgs;
    type Output = String;

    fn name(&self) -> &str {
        "memory"
    }

    fn prompt_guide(&self) -> Option<&str> {
        Some("Use `memory` to search distilled memory, past conversations, or inbox messages, and to self-manage your working rules and seat notes (`read_self`, `update_self_notes`, `update_self_rules`) as you learn workspace conventions or lessons.")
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
         read and update your own working rules and seat notes (`read_self`, `update_self_notes`, `update_self_rules`)."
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
                if ctx.turn == Turn::Background {
                    return Err(AppError::Validation(
                        "a background session only reads; it has no inbox".to_owned(),
                    ));
                }
                TeamInbox::new(self.message_store.clone(), self.agent_manager.clone())
                    .run(ctx, json!({ "action": "check" }))
                    .await
            }
            MemoryAction::ReadSelf
            | MemoryAction::UpdateSelfNotes
            | MemoryAction::UpdateSelfRules => self.call_self_action(ctx, args).await,
        }
    }
}

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;
