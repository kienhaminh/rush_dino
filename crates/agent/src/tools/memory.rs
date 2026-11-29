use std::sync::Arc;

use async_trait::async_trait;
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
    tool_registry::Tool,
    runtime_context::current_tool_execution_context,
};

const SELF_NOTES_WRITE_MAX_CHARS: usize = 8000;
const SELF_RULES_WRITE_MAX_CHARS: usize = 4000;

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
}

#[async_trait]
impl Tool for MemoryTool {
    fn name(&self) -> &str {
        "memory"
    }

    fn concurrency_safe(&self) -> bool {
        false
    }

    fn description(&self) -> &str {
        "Search long-term Memory/Observations (`search_memory`), search/read conversation history \
         (`search_history`, `read_history`, `get_history`), check your unread inbox (`inbox`), or \
         read and update your own working rules and seat notes (`read_self`, `update_self_notes`, `update_self_rules`)."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": [
                        "search_memory",
                        "search_history",
                        "read_history",
                        "get_history",
                        "inbox",
                        "read_self",
                        "update_self_notes",
                        "update_self_rules"
                    ],
                    "description": "Recall, inbox, or self-management action to execute"
                },
                "query": { "type": "string", "description": "Search terms (search_memory, search_history)" },
                "limit": { "type": "integer", "description": "Maximum results to return" },
                "conversation_id": { "type": "string", "description": "Target conversation id (read_history, get_history)" },
                "message_id": { "type": "string", "description": "Specific message id (get_history)" },
                "offset": { "type": "integer", "description": "Turn offset (read_history)" },
                "source": { "type": "string", "description": "Optional source filter (search_history)" },
                "before": { "type": "object", "description": "Cursor {createdAt, messageId, rank} for pagination" },
                "content": { "type": "string", "description": "Markdown text for update_self_notes (max 8000 chars) or update_self_rules (max 4000 chars)" }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("action is required".to_owned()))?;

        match action {
            "search_memory" => {
                let mut forward = Map::new();
                if let Some(q) = args.get("query") {
                    forward.insert("query".to_owned(), q.clone());
                }
                if let Some(limit) = args.get("limit") {
                    forward.insert("maxResults".to_owned(), limit.clone());
                }
                MemoryRecall::new(ObservationStore::new(self.pool.clone()))
                    .run(Value::Object(forward))
                    .await
            }
            "search_history" | "read_history" | "get_history" => {
                let mapped_action = match action {
                    "search_history" => "search",
                    "read_history" => "read",
                    _ => "get",
                };
                let mut forward = Map::new();
                forward.insert("action".to_owned(), Value::String(mapped_action.to_owned()));
                for (src, dst) in [
                    ("query", "query"),
                    ("limit", "limit"),
                    ("conversation_id", "conversationId"),
                    ("message_id", "messageId"),
                    ("offset", "offset"),
                    ("source", "source"),
                    ("before", "before"),
                ] {
                    if let Some(val) = args.get(src).filter(|v| !v.is_null()) {
                        forward.insert(dst.to_owned(), val.clone());
                    }
                }
                HistoryRecall::new(self.pool.clone())
                    .run(Value::Object(forward))
                    .await
            }
            "inbox" => {
                if current_tool_execution_context().is_some_and(|ctx| ctx.turn == Turn::Background) {
                    return Err(AppError::Validation(
                        "a background session only reads; it has no inbox".to_owned(),
                    ));
                }
                TeamInbox::new(self.message_store.clone(), self.agent_manager.clone())
                    .run(json!({ "action": "check" }))
                    .await
            }
            "read_self" | "update_self_notes" | "update_self_rules" => {
                let ctx = current_tool_execution_context();
                if ctx.as_ref().is_some_and(|c| c.turn == Turn::Background) {
                    return Err(AppError::Validation(
                        "a background session cannot read or update bot self-management state"
                            .to_owned(),
                    ));
                }
                if action != "read_self"
                    && ctx
                        .as_ref()
                        .and_then(crate::channel_turn::channel_of_context)
                        .is_some()
                {
                    return Err(AppError::Validation(
                        "a turn from an outside channel cannot change the bot's rules or seat notes"
                            .to_owned(),
                    ));
                }
                let actor_id = ctx
                    .map(|c| c.actor_id)
                    .filter(|id| !id.trim().is_empty())
                    .unwrap_or_else(|| crate::agent_manager::MAIN_BOT_ID.to_owned());
                match action {
                    "read_self" => {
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
                    "update_self_notes" => {
                        let content = args
                            .get("content")
                            .and_then(Value::as_str)
                            .ok_or_else(|| {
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
                    _ => {
                        let content = args
                            .get("content")
                            .and_then(Value::as_str)
                            .ok_or_else(|| {
                                AppError::Validation("content is required for update_self_rules".to_owned())
                            })?;
                        let trimmed = content.trim();
                        if trimmed.chars().count() > SELF_RULES_WRITE_MAX_CHARS {
                            return Err(AppError::Validation(format!(
                                "self rules must be {SELF_RULES_WRITE_MAX_CHARS} characters or fewer"
                            )));
                        }
                        self.agent_manager.update_self_rules(&actor_id, trimmed).await?;
                        Ok(json!({
                            "botId": actor_id,
                            "saved": true,
                        })
                        .to_string())
                    }
                }
            }
            other => Err(AppError::Validation(format!("unknown action: {other}"))),
        }
    }
}

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;
