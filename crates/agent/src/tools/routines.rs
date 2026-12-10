use std::sync::Arc;

use async_trait::async_trait;
use chrono::Utc;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use sqlx::SqlitePool;

use rushdino_common::{error::RefusalKind, AppError, Result};

use super::require_non_empty;
use crate::{
    agent_loops::{AgentLoop, AgentLoopStore, CreateAgentLoopInput, UpdateAgentLoopInput},
    agent_manager::{AgentManager, MAIN_BOT_ID},
    caller::{Caller, Turn},
    team_ops::normalize_agent_name,
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RoutineAction {
    List,
    Get,
    ListRuns,
    Create,
    Update,
    Delete,
}

#[derive(Deserialize, JsonSchema)]
pub struct RoutinesArgs {
    /// Routine operation to execute
    pub action: RoutineAction,
    /// Routine id (`get`, `list_runs`, `update`, `delete`)
    pub id: Option<String>,
    /// Target bot id (`list`, `create`; peer bots are scoped to themselves)
    pub agent_id: Option<String>,
    /// Routine display name (`create`, `update`)
    pub name: Option<String>,
    /// Prompt dispatched into the bot inbox on each run (`create`, `update`)
    pub prompt: Option<String>,
    /// Interval in seconds between runs; pass null to clear on update
    #[serde(default, deserialize_with = "super::deserialize_double_option")]
    pub interval_secs: Option<Option<i64>>,
    /// 5-field cron expression; pass null to clear on update
    #[serde(default, deserialize_with = "super::deserialize_double_option")]
    pub cron_expr: Option<Option<String>>,
    /// Schedule timezone (`UTC` or `local`)
    #[serde(default, deserialize_with = "super::deserialize_double_option")]
    pub timezone: Option<Option<String>>,
    /// Suppress delivery when reply is `[NO_UPDATE]` or empty
    pub quiet_if_empty: Option<bool>,
    /// Whether the recurring schedule is active
    pub enabled: Option<bool>,
    /// Optional model tier (`fast`, `balanced`, `deep`)
    #[serde(default, deserialize_with = "super::deserialize_double_option")]
    pub model_tier: Option<Option<String>>,
    /// Maximum run history rows to return (`list_runs`, default 20)
    pub limit: Option<i64>,
}

/// In-process recurring routine (`agent_loops`) management tool for Main and peer bots.
pub struct RoutinesTool {
    store: AgentLoopStore,
    agent_manager: Arc<AgentManager>,
    pool: Arc<SqlitePool>,
}

impl RoutinesTool {
    pub fn new(pool: Arc<SqlitePool>, agent_manager: Arc<AgentManager>) -> Self {
        Self {
            store: AgentLoopStore::new(pool.clone()),
            agent_manager,
            pool,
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

#[async_trait]
impl TypedTool for RoutinesTool {
    type Args = RoutinesArgs;
    type Output = String;

    fn name(&self) -> &str {
        "routines"
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin("routines", ToolCategory::Registered)
    }

    fn concurrency_safe_for_args(&self, args: &serde_json::Value) -> bool {
        matches!(
            args.get("action").and_then(serde_json::Value::as_str),
            Some("list" | "get" | "list_runs")
        )
    }

    fn description(&self) -> &str {
        "List, inspect, create, update, or delete recurring scheduled routines (`agent_loops`) \
         and check their run history (`list_runs`)."
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let actor_id = normalize_agent_name(ctx.actor_or_main());
        let actor_id = if actor_id.is_empty() {
            MAIN_BOT_ID.to_owned()
        } else {
            actor_id
        };
        let in_channel = crate::channel_turn::channel_of_context(ctx).is_some();
        let is_main = Caller::from_context(ctx)
            .as_ref()
            .is_some_and(Caller::is_main)
            && !in_channel;
        let is_mutating = matches!(
            args.action,
            RoutineAction::Create | RoutineAction::Update | RoutineAction::Delete
        );

        if ctx.turn == Turn::Background && is_mutating {
            return Err(forbidden(
                "background_turn_read_only",
                "routines cannot be modified in read-only background turns",
            ));
        }
        if in_channel && is_mutating {
            return Err(forbidden(
                "channel_turn_forbidden",
                "a turn from an outside channel cannot create, update, or delete routines",
            ));
        }

        let now = Utc::now();
        match args.action {
            RoutineAction::List => {
                let requested = args
                    .agent_id
                    .as_deref()
                    .map(normalize_agent_name)
                    .filter(|s| !s.is_empty());
                let filter = if is_main { requested } else { Some(actor_id) };
                let items = self.store.list(filter.as_deref()).await?;
                Ok(json!({ "items": items }).to_string())
            }
            RoutineAction::Get => {
                let id = require_non_empty(args.id, "id")?;
                let item = self.load_checked(&id, &actor_id, is_main).await?;
                Ok(json!(item).to_string())
            }
            RoutineAction::ListRuns => {
                let id = require_non_empty(args.id, "id")?;
                let _ = self.load_checked(&id, &actor_id, is_main).await?;
                let limit = args.limit.unwrap_or(20);
                let items = self.store.list_runs(&id, limit).await?;
                Ok(json!({ "items": items }).to_string())
            }
            RoutineAction::Create => {
                // Only the runtime's authenticated chat context may select the destination.
                let origin = ctx
                    .root_chat
                    .as_ref()
                    .map(|root| root.conversation_id.as_str())
                    .or(ctx.operator_chat_id.as_deref())
                    .or_else(|| is_main.then_some(ctx.conversation_id.as_deref()).flatten());
                let origin = match origin {
                    Some(id) => {
                        let exists: bool = sqlx::query_scalar(
                            "SELECT EXISTS(SELECT 1 FROM conversations WHERE id=? AND owner_id='local' AND source IN ('desktop','session','desktop_peer') AND archived_at IS NULL)",
                        ).bind(id).fetch_one(self.pool.as_ref()).await?;
                        if !exists {
                            return Err(forbidden(
                                "routine_origin_unavailable",
                                "the originating chat is unavailable",
                            ));
                        }
                        Some(id)
                    }
                    None => None,
                };
                let requested = args
                    .agent_id
                    .as_deref()
                    .map(normalize_agent_name)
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
                    .create_with_origin(
                        &self.agent_manager,
                        CreateAgentLoopInput {
                            agent_id: target_agent,
                            name: require_non_empty(args.name, "name")?,
                            prompt: require_non_empty(args.prompt, "prompt")?,
                            interval_secs: args.interval_secs.flatten(),
                            cron_expr: args.cron_expr.flatten(),
                            enabled: args.enabled,
                            model_tier: args.model_tier.flatten(),
                            timezone: args.timezone.flatten(),
                            quiet_if_empty: args.quiet_if_empty,
                        },
                        now,
                        origin,
                    )
                    .await?;
                Ok(json!(created).to_string())
            }
            RoutineAction::Update => {
                let id = require_non_empty(args.id, "id")?;
                let _ = self.load_checked(&id, &actor_id, is_main).await?;
                let updated = self
                    .store
                    .update(
                        &id,
                        UpdateAgentLoopInput {
                            name: args.name,
                            prompt: args.prompt,
                            interval_secs: args.interval_secs,
                            cron_expr: args.cron_expr,
                            enabled: args.enabled,
                            model_tier: args.model_tier,
                            timezone: args.timezone,
                            quiet_if_empty: args.quiet_if_empty,
                        },
                        now,
                    )
                    .await?;
                Ok(json!(updated).to_string())
            }
            RoutineAction::Delete => {
                let id = require_non_empty(args.id, "id")?;
                let _ = self.load_checked(&id, &actor_id, is_main).await?;
                self.store.delete(&id).await?;
                Ok(json!({ "deleted": true, "id": id }).to_string())
            }
        }
    }
}

#[cfg(test)]
#[path = "routines_tests.rs"]
mod tests;
