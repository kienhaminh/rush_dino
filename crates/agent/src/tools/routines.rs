use std::sync::Arc;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use sqlx::SqlitePool;

use rushdino_common::{AppError, Result};

use super::arg_types::ModelTierArg;
use crate::{
    agent_loops::{AgentLoopStore, BotRoutines, NewRoutine, UpdateAgentLoopInput},
    agent_manager::AgentManager,
    skill_manager::SkillManager,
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

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleKindArg {
    Recurring,
    Once,
}

impl ScheduleKindArg {
    fn as_str(self) -> &'static str {
        match self {
            Self::Recurring => "recurring",
            Self::Once => "once",
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryModeArg {
    NewThread,
    SameThread,
}

impl DeliveryModeArg {
    fn as_str(self) -> &'static str {
        match self {
            Self::NewThread => "new_thread",
            Self::SameThread => "same_thread",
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
    #[serde(alias = "agent_id")]
    pub bot_id: Option<String>,
    /// Routine or check-in display name (`create`, `update`)
    pub name: Option<String>,
    /// Prompt dispatched on each run (required unless `skill_name` is set)
    pub prompt: Option<String>,
    /// Schedule kind (`recurring` default, or `once` for a one-shot check-in)
    pub schedule_kind: Option<ScheduleKindArg>,
    /// RFC 3339 timestamp with timezone for a one-shot check-in; pass null to clear on update
    #[serde(default, deserialize_with = "super::deserialize_double_option")]
    pub run_at: Option<Option<String>>,
    /// Relative delay in seconds for a one-shot check-in (`create`, mutually exclusive with `run_at`)
    pub after_seconds: Option<i64>,
    /// Delivery mode (`new_thread` default for recurring, `same_thread` default for once)
    pub delivery_mode: Option<DeliveryModeArg>,
    /// Optional installed skill name to bind as a live playbook; pass null to clear on update
    #[serde(default, deserialize_with = "super::deserialize_double_option")]
    pub skill_name: Option<Option<String>>,
    /// Optional JSON object of user-specific playbook settings (max 8 KiB); pass null to clear on update
    #[serde(default, deserialize_with = "super::deserialize_double_option")]
    pub playbook_settings: Option<Option<serde_json::Map<String, serde_json::Value>>>,
    /// Optional previous one-shot check-in ID when chaining a follow-up check-in
    #[serde(alias = "parent_loop_id")]
    pub parent_routine_id: Option<String>,
    /// Maximum follow-up check-ins allowed in a one-shot chain (0..=3)
    pub max_rearms: Option<i64>,
    /// Interval in seconds between runs, at least 900 (15 minutes); pass null to clear on update
    #[serde(default, deserialize_with = "super::deserialize_double_option")]
    pub interval_secs: Option<Option<i64>>,
    /// 5-field cron expression whose runs are at least 15 minutes apart; pass null to clear on update
    #[serde(default, deserialize_with = "super::deserialize_double_option")]
    pub cron_expr: Option<Option<String>>,
    /// Schedule timezone; null clears on update
    #[serde(default, deserialize_with = "super::deserialize_double_option")]
    pub timezone: Option<Option<TimezoneArg>>,
    /// Suppress delivery when reply is `[NO_UPDATE]`, `[NO_REPLY]`, `[quiet]`, or empty
    pub quiet_if_empty: Option<bool>,
    /// Whether the schedule is active
    pub enabled: Option<bool>,
    /// Model tier for the routine's runs; null clears on update
    #[serde(default, deserialize_with = "super::deserialize_double_option")]
    pub model_tier: Option<Option<ModelTierArg>>,
    /// Maximum run history rows to return (`list_runs`, default 20)
    pub limit: Option<i64>,
}

/// In-process recurring routine, playbook, and one-shot check-in management tool.
pub struct RoutinesTool {
    store: AgentLoopStore,
    agent_manager: Arc<AgentManager>,
    skills: Option<Arc<SkillManager>>,
}

impl RoutinesTool {
    pub fn new(pool: Arc<SqlitePool>, agent_manager: Arc<AgentManager>) -> Self {
        Self {
            store: AgentLoopStore::new(pool),
            agent_manager,
            skills: None,
        }
    }

    pub fn with_skills(mut self, skills: Arc<SkillManager>) -> Self {
        self.skills = Some(skills);
        self
    }

    pub fn with_safety(mut self, safety: Arc<crate::safety::Safety>) -> Self {
        self.store = self.store.with_safety(safety);
        self
    }
}

#[async_trait]
impl TypedTool for RoutinesTool {
    type Args = RoutinesArgs;
    type Output = String;

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::ROUTINES;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Registered)
    }

    fn concurrency_safe_for_args(&self, args: &serde_json::Value) -> bool {
        matches!(
            args.get("action").and_then(serde_json::Value::as_str),
            Some("list" | "get" | "list_runs")
        )
    }

    fn offered(&self, ctx: &ToolContext) -> bool {
        ctx.delegation_depth == 0
            && ctx.root_chat.is_none()
            && ctx.internal_peer_message.is_none()
            && !ctx.actor().is_empty()
            && (ctx.turn == crate::caller::TurnAuthority::Operator
                || crate::channel_turn::channel_of_context(ctx).is_some())
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        if !self.offered(ctx) {
            return Err(AppError::forbidden(
                "delegation_forbidden",
                "routines is unavailable in a delegated turn",
            ));
        }
        let routines = BotRoutines::for_turn_with_skills(
            &self.store,
            &self.agent_manager,
            self.skills.as_deref(),
            ctx,
        );
        // Routines and runs are the HTTP records, serialized in camelCase.
        Ok(snake_case_keys(match args.action {
            RoutineAction::List => {
                let items = routines.list(args.bot_id.as_deref()).await?;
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
                        agent_id: args.bot_id,
                        name: args.name,
                        prompt: args.prompt,
                        schedule_kind: args.schedule_kind.map(|k| k.as_str().to_owned()),
                        run_at: args.run_at.flatten(),
                        after_seconds: args.after_seconds,
                        delivery_mode: args.delivery_mode.map(|m| m.as_str().to_owned()),
                        skill_name: args.skill_name.flatten(),
                        playbook_settings: args
                            .playbook_settings
                            .flatten()
                            .map(serde_json::Value::Object),
                        parent_loop_id: args.parent_routine_id,
                        max_rearms: args.max_rearms,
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
                            run_at: args.run_at,
                            delivery_mode: args.delivery_mode.map(|m| m.as_str().to_owned()),
                            skill_name: args.skill_name,
                            playbook_settings: args
                                .playbook_settings
                                .map(|opt| opt.map(serde_json::Value::Object)),
                            max_rearms: args.max_rearms,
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
