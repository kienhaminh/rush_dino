use std::sync::Arc;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use sqlx::SqlitePool;

use rushdino_common::Result;

use super::arg_types::ModelTierArg;
use crate::{
    agent_loops::{AgentLoopStore, BotRoutines, NewRoutine, UpdateAgentLoopInput},
    agent_manager::AgentManager,
    tool_contract::{snake_case_keys, ToolCategory, ToolContext, ToolMetadata, TypedTool},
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

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
pub enum TimezoneArg {
    #[serde(rename = "UTC", alias = "utc")]
    Utc,
    /// The computer's local time
    #[serde(rename = "local")]
    Local,
}

impl TimezoneArg {
    fn as_str(self) -> &'static str {
        match self {
            Self::Utc => "UTC",
            Self::Local => "local",
        }
    }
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
    /// Schedule timezone; null clears on update
    #[serde(default, deserialize_with = "super::deserialize_double_option")]
    pub timezone: Option<Option<TimezoneArg>>,
    /// Suppress delivery when reply is `[NO_UPDATE]` or empty
    pub quiet_if_empty: Option<bool>,
    /// Whether the recurring schedule is active
    pub enabled: Option<bool>,
    /// Model tier for the routine's runs; null clears on update
    #[serde(default, deserialize_with = "super::deserialize_double_option")]
    pub model_tier: Option<Option<ModelTierArg>>,
    /// Maximum run history rows to return (`list_runs`, default 20)
    pub limit: Option<i64>,
}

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
        let routines = BotRoutines::for_turn(&self.store, &self.agent_manager, ctx);
        // Routines and runs are the HTTP records, serialized in camelCase.
        Ok(snake_case_keys(match args.action {
            RoutineAction::List => {
                let items = routines.list(args.agent_id.as_deref()).await?;
                json!({ "items": items })
            }
            RoutineAction::Get => json!(routines.get(args.id).await?),
            RoutineAction::ListRuns => {
                let items = routines.list_runs(args.id, args.limit).await?;
                json!({ "items": items })
            }
            RoutineAction::Create => json!(
                routines
                    .create(NewRoutine {
                        agent_id: args.agent_id,
                        name: args.name,
                        prompt: args.prompt,
                        interval_secs: args.interval_secs.flatten(),
                        cron_expr: args.cron_expr.flatten(),
                        enabled: args.enabled,
                        model_tier: args.model_tier.flatten().map(|t| t.as_str().to_owned()),
                        timezone: args.timezone.flatten().map(|tz| tz.as_str().to_owned()),
                        quiet_if_empty: args.quiet_if_empty,
                    })
                    .await?
            ),
            RoutineAction::Update => json!(
                routines
                    .update(
                        args.id,
                        UpdateAgentLoopInput {
                            name: args.name,
                            prompt: args.prompt,
                            interval_secs: args.interval_secs,
                            cron_expr: args.cron_expr,
                            enabled: args.enabled,
                            model_tier: args
                                .model_tier
                                .map(|tier| tier.map(|t| t.as_str().to_owned())),
                            timezone: args.timezone.map(|tz| tz.map(|tz| tz.as_str().to_owned())),
                            quiet_if_empty: args.quiet_if_empty,
                        },
                    )
                    .await?
            ),
            RoutineAction::Delete => {
                let id = routines.delete(args.id).await?;
                json!({ "deleted": true, "id": id })
            }
        })
        .to_string())
    }
}

#[cfg(test)]
#[path = "routines_tests.rs"]
mod tests;
