use std::sync::Arc;

use async_trait::async_trait;
use chrono::Utc;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use rushdino_common::{error::RefusalKind, AppError, Result};

use crate::{
    agent_loops::{AgentLoop, AgentLoopStore, CreateAgentLoopInput, UpdateAgentLoopInput},
    agent_manager::{AgentManager, MAIN_BOT_ID},
    caller::Turn,
    runtime_context::current_tool_execution_context,
    team_ops::normalize_agent_name,
    tool_registry::Tool,
};

/// In-process recurring routine (`agent_loops`) management tool for Main and peer bots.
pub struct RoutinesTool {
    store: AgentLoopStore,
    agent_manager: Arc<AgentManager>,
}

impl RoutinesTool {
    pub fn new(pool: Arc<SqlitePool>, agent_manager: Arc<AgentManager>) -> Self {
        Self {
            store: AgentLoopStore::new(pool),
            agent_manager,
        }
    }

    async fn load_checked(&self, id: &str, actor_id: &str, is_main: bool) -> Result<AgentLoop> {
        let existing = self
            .store
            .get(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("unknown routine: {id}")))?;
        if !is_main && existing.agent_id != actor_id {
            return Err(forbidden(
                "routine_not_yours",
                "peer bots may only manage their own routines",
            ));
        }
        Ok(existing)
    }
}

fn forbidden(code: &'static str, message: impl Into<String>) -> AppError {
    AppError::Refused {
        kind: RefusalKind::Forbidden,
        code,
        message: message.into(),
    }
}

fn required_str(args: &Value, key: &str) -> Result<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| AppError::Validation(format!("{key} is required")))
}

fn opt_str(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(Value::as_str).map(str::to_owned)
}

#[async_trait]
impl Tool for RoutinesTool {
    fn name(&self) -> &str {
        "routines"
    }

    fn description(&self) -> &str {
        "List, inspect, create, update, or delete recurring scheduled routines (`agent_loops`) \
         and check their run history (`list_runs`)."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["list", "get", "list_runs", "create", "update", "delete"],
                    "description": "Routine operation to execute"
                },
                "id": { "type": "string", "description": "Routine id (get, list_runs, update, delete)" },
                "agent_id": { "type": "string", "description": "Target bot id (list, create; peer bots are scoped to themselves)" },
                "name": { "type": "string", "description": "Routine display name (create, update)" },
                "prompt": { "type": "string", "description": "Prompt dispatched into the bot inbox on each run (create, update)" },
                "interval_secs": { "type": ["integer", "null"], "description": "Interval in seconds between runs; pass null to clear on update" },
                "cron_expr": { "type": ["string", "null"], "description": "5-field cron expression; pass null to clear on update" },
                "timezone": { "type": ["string", "null"], "description": "Schedule timezone (`UTC` or `local`)" },
                "quiet_if_empty": { "type": "boolean", "description": "Suppress delivery when reply is `[NO_UPDATE]` or empty" },
                "enabled": { "type": "boolean", "description": "Whether the recurring schedule is active" },
                "model_tier": { "type": ["string", "null"], "description": "Optional model tier (`fast`, `balanced`, `deep`)" },
                "limit": { "type": "integer", "description": "Maximum run history rows to return (list_runs, default 20)" }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let action = required_str(&args, "action")?;
        let ctx = current_tool_execution_context();
        let (actor_id, turn) = match ctx {
            Some(c) => (normalize_agent_name(&c.actor_id), c.turn),
            None => (MAIN_BOT_ID.to_owned(), Turn::Main),
        };
        let actor_id = if actor_id.is_empty() {
            MAIN_BOT_ID.to_owned()
        } else {
            actor_id
        };
        let is_main = actor_id == MAIN_BOT_ID;

        if turn == Turn::Background && matches!(action.as_str(), "create" | "update" | "delete") {
            return Err(forbidden(
                "background_turn_read_only",
                "routines cannot be modified in read-only background turns",
            ));
        }

        let now = Utc::now();
        match action.as_str() {
            "list" => {
                let requested = opt_str(&args, "agent_id")
                    .map(|id| normalize_agent_name(&id))
                    .filter(|s| !s.is_empty());
                let filter = if is_main {
                    requested
                } else {
                    Some(actor_id)
                };
                let items = self.store.list(filter.as_deref()).await?;
                Ok(json!({ "items": items }).to_string())
            }
            "get" => {
                let id = required_str(&args, "id")?;
                let item = self.load_checked(&id, &actor_id, is_main).await?;
                Ok(json!(item).to_string())
            }
            "list_runs" => {
                let id = required_str(&args, "id")?;
                let _ = self.load_checked(&id, &actor_id, is_main).await?;
                let limit = args.get("limit").and_then(Value::as_i64).unwrap_or(20);
                let items = self.store.list_runs(&id, limit).await?;
                Ok(json!({ "items": items }).to_string())
            }
            "create" => {
                let requested = opt_str(&args, "agent_id")
                    .map(|id| normalize_agent_name(&id))
                    .filter(|s| !s.is_empty());
                let target_agent = match requested {
                    Some(id) if !is_main && id != actor_id => {
                        return Err(forbidden(
                            "routine_not_yours",
                            "peer bots may only create routines for themselves",
                        ));
                    }
                    Some(id) => id,
                    None => actor_id,
                };
                let created = self
                    .store
                    .create(
                        &self.agent_manager,
                        CreateAgentLoopInput {
                            agent_id: target_agent,
                            name: required_str(&args, "name")?,
                            prompt: required_str(&args, "prompt")?,
                            interval_secs: args.get("interval_secs").and_then(Value::as_i64),
                            cron_expr: opt_str(&args, "cron_expr"),
                            enabled: args.get("enabled").and_then(Value::as_bool),
                            model_tier: opt_str(&args, "model_tier"),
                            timezone: opt_str(&args, "timezone"),
                            quiet_if_empty: args.get("quiet_if_empty").and_then(Value::as_bool),
                        },
                        now,
                    )
                    .await?;
                Ok(json!(created).to_string())
            }
            "update" => {
                let id = required_str(&args, "id")?;
                let _ = self.load_checked(&id, &actor_id, is_main).await?;
                let updated = self
                    .store
                    .update(
                        &id,
                        UpdateAgentLoopInput {
                            name: opt_str(&args, "name"),
                            prompt: opt_str(&args, "prompt"),
                            interval_secs: args
                                .get("interval_secs")
                                .map(|value| value.as_i64()),
                            cron_expr: args
                                .get("cron_expr")
                                .map(|value| value.as_str().map(str::to_owned)),
                            enabled: args.get("enabled").and_then(Value::as_bool),
                            model_tier: args
                                .get("model_tier")
                                .map(|value| value.as_str().map(str::to_owned)),
                            timezone: args
                                .get("timezone")
                                .map(|value| value.as_str().map(str::to_owned)),
                            quiet_if_empty: args.get("quiet_if_empty").and_then(Value::as_bool),
                        },
                        now,
                    )
                    .await?;
                Ok(json!(updated).to_string())
            }
            "delete" => {
                let id = required_str(&args, "id")?;
                let _ = self.load_checked(&id, &actor_id, is_main).await?;
                self.store.delete(&id).await?;
                Ok(json!({ "deleted": true, "id": id }).to_string())
            }
            other => Err(AppError::Validation(format!("unknown action: {other}"))),
        }
    }
}

#[cfg(test)]
#[path = "routines_tests.rs"]
mod tests;
