//! Spawn, inspect, wait on, and cancel owned child subagents (`fresh` and `fork`).

use std::sync::Arc;

use async_trait::async_trait;
use rushdino_common::{AppError, Result};
use rushdino_providers::ModelTier;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use super::arg_types::ModelTierArg;
use crate::{
    engine::subagents::{
        SubagentMode, SubagentRunner, SubagentSpawnParams, DEFAULT_SUBAGENT_MAX_ITERATIONS,
        DEFAULT_SUBAGENT_TIMEOUT_SECS, DEFAULT_WAIT_TIMEOUT_SECS,
    },
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SubagentAction {
    Spawn,
    Status,
    Wait,
    Cancel,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SubagentModeArg {
    Fresh,
    Fork,
}

impl From<SubagentModeArg> for SubagentMode {
    fn from(arg: SubagentModeArg) -> Self {
        match arg {
            SubagentModeArg::Fresh => Self::Fresh,
            SubagentModeArg::Fork => Self::Fork,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SubagentArgs {
    pub action: SubagentAction,
    /// Focused task prompt for spawn.
    pub task: Option<String>,
    /// Context mode for spawn (fresh or fork, default fresh).
    pub mode: Option<SubagentModeArg>,
    /// When true, restrict the subagent strictly to read-only tools.
    pub read_only: Option<bool>,
    /// When true, block until the spawned subagent completes (default false).
    pub wait: Option<bool>,
    /// Maximum tool iterations for spawn (1..=15, default 8).
    pub max_iterations: Option<usize>,
    /// Timeout in seconds (spawn 10..=600 default 180; wait 1..=300 default 120).
    pub timeout_secs: Option<u64>,
    /// Optional model capability tier override for spawn.
    pub model_tier: Option<ModelTierArg>,
    /// Owned subagent run id for status or cancel.
    pub run_id: Option<String>,
    /// Owned subagent run ids to await for wait.
    pub run_ids: Option<Vec<String>>,
}

pub struct SubagentTool {
    runner: Arc<SubagentRunner>,
}

impl SubagentTool {
    pub fn new(runner: Arc<SubagentRunner>) -> Self {
        Self { runner }
    }
}

#[async_trait]
impl TypedTool for SubagentTool {
    type Args = SubagentArgs;
    type Output = Value;

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::SUBAGENT;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Agents)
    }

    fn concurrency_safe_for_args(&self, args: &Value) -> bool {
        matches!(
            args.get("action").and_then(Value::as_str),
            Some("status" | "wait")
        )
    }

    fn offered(&self, ctx: &ToolContext) -> bool {
        SubagentRunner::is_spawn_context_allowed(ctx)
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        SubagentRunner::validate_spawn_context(ctx)?;
        match args.action {
            SubagentAction::Spawn => {
                let task = super::require_non_empty(args.task, "task")?;
                let model_tier = args.model_tier.and_then(|t| ModelTier::parse(t.as_str()));
                let params = SubagentSpawnParams {
                    task,
                    mode: args.mode.map(Into::into).unwrap_or_default(),
                    read_only: args.read_only.unwrap_or(false),
                    max_iterations: args
                        .max_iterations
                        .unwrap_or(DEFAULT_SUBAGENT_MAX_ITERATIONS),
                    timeout_secs: args.timeout_secs.unwrap_or(DEFAULT_SUBAGENT_TIMEOUT_SECS),
                    model_tier,
                };
                let result = self
                    .runner
                    .spawn(ctx, params, args.wait.unwrap_or(false))
                    .await?;
                Ok(json!(result))
            }
            SubagentAction::Status => {
                let runs = self.runner.status(ctx, args.run_id.as_deref()).await?;
                Ok(json!({ "runs": runs }))
            }
            SubagentAction::Wait => {
                let run_ids = args
                    .run_ids
                    .filter(|ids| !ids.is_empty())
                    .ok_or_else(|| AppError::Validation("run_ids is required".to_owned()))?;
                let timeout_secs = args.timeout_secs.unwrap_or(DEFAULT_WAIT_TIMEOUT_SECS);
                let results = self
                    .runner
                    .wait_for_runs(ctx, &run_ids, timeout_secs)
                    .await?;
                Ok(json!({ "results": results }))
            }
            SubagentAction::Cancel => {
                let run_id = super::require_non_empty(args.run_id, "run_id")?;
                let run = self.runner.cancel(ctx, &run_id).await?;
                Ok(json!(run))
            }
        }
    }
}
