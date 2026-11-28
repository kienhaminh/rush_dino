use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Map, Value};
use sqlx::SqlitePool;

use rushdino_common::{jev::JevClient, AppError, Result};

use crate::{
    agent_manager::AgentManager,
    agent_message_store::AgentMessageStore,
    caller::Turn,
    memory::MemoryManager,
    observations::ObservationStore,
    recall::{history::HistoryRecall, memory::MemoryRecall},
    team_inbox::TeamInbox,
    tool_registry::Tool,
    runtime_context::current_tool_execution_context,
};

/// Unified in-process recall and inbox tool (`search_memory`, `search_history`, `read_history`,
/// `get_history`, and `inbox`).
pub struct MemoryTool {
    memory: Arc<MemoryManager>,
    pool: Arc<SqlitePool>,
    jev: Option<Arc<JevClient>>,
    message_store: Arc<AgentMessageStore>,
    agent_manager: Arc<AgentManager>,
}

impl MemoryTool {
    pub fn new(
        memory: Arc<MemoryManager>,
        pool: Arc<SqlitePool>,
        jev: Option<Arc<JevClient>>,
        message_store: Arc<AgentMessageStore>,
        agent_manager: Arc<AgentManager>,
    ) -> Self {
        Self {
            memory,
            pool,
            jev,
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
        true
    }

    fn description(&self) -> &str {
        "Search long-term Memory/Observations (`search_memory`), search/read conversation history \
         (`search_history`, `read_history`, `get_history`), or check your unread inbox (`inbox`)."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["search_memory", "search_history", "read_history", "get_history", "inbox"],
                    "description": "Recall or inbox action to execute"
                },
                "query": { "type": "string", "description": "Search terms (search_memory, search_history)" },
                "limit": { "type": "integer", "description": "Maximum results to return" },
                "conversation_id": { "type": "string", "description": "Target conversation id (read_history, get_history)" },
                "message_id": { "type": "string", "description": "Specific message id (get_history)" },
                "offset": { "type": "integer", "description": "Turn offset (read_history)" },
                "source": { "type": "string", "description": "Optional source filter (search_history)" },
                "before": { "type": "object", "description": "Cursor {createdAt, messageId, rank} for pagination" }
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
                MemoryRecall::new(
                    self.memory.clone(),
                    ObservationStore::new(self.pool.clone()),
                    self.jev.clone(),
                )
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
            other => Err(AppError::Validation(format!("unknown action: {other}"))),
        }
    }
}

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;
