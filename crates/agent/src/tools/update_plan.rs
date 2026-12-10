use std::sync::Arc;

use async_trait::async_trait;
use rushdino_common::{AppError, Result};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use sqlx::SqlitePool;

use crate::{
    runtime::{store::RunStore, RunPlanStep, RunPlanStepStatus},
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

/// Most steps a plan may hold.
pub const MAX_PLAN_STEPS: usize = 10;
/// Longest step title, in characters.
pub const MAX_STEP_TITLE_CHARS: usize = 80;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdatePlanArgs {
    /// The whole plan, every call: 1 to 10 steps in order, at most one `in_progress`.
    #[schemars(length(min = 1, max = 10))]
    pub steps: Vec<UpdatePlanStep>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdatePlanStep {
    /// Short action title in the user's language, such as `Read the presence code` (1 to 80 characters).
    #[schemars(length(min = 1, max = 80))]
    pub title: String,
    /// `pending`, `in_progress` (the step you are on now), or `done`.
    pub status: RunPlanStepStatus,
}

/// Lets a bot keep a short step plan for its current run. The app shows only the title of the
/// step in progress as the bot's status; the plan itself is never posted in the chat.
pub struct UpdatePlanTool {
    pool: Arc<SqlitePool>,
    commit_notifier: Option<Arc<crate::ConversationCommitNotifier>>,
}

impl UpdatePlanTool {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self {
            pool,
            commit_notifier: None,
        }
    }

    pub fn with_commit_notifier(
        mut self,
        notifier: Arc<crate::ConversationCommitNotifier>,
    ) -> Self {
        self.commit_notifier = Some(notifier);
        self
    }
}

/// Trims and checks the steps: 1..=10 of them, non-empty titles up to 80 characters, at most one
/// in progress.
pub fn validate_plan(steps: Vec<UpdatePlanStep>) -> Result<Vec<RunPlanStep>> {
    if steps.is_empty() || steps.len() > MAX_PLAN_STEPS {
        return Err(AppError::Validation(format!(
            "steps must hold 1 to {MAX_PLAN_STEPS} items"
        )));
    }
    let plan = steps
        .into_iter()
        .map(|step| {
            let title = step.title.split_whitespace().collect::<Vec<_>>().join(" ");
            let len = title.chars().count();
            if len == 0 || len > MAX_STEP_TITLE_CHARS {
                return Err(AppError::Validation(format!(
                    "each step title must have 1 to {MAX_STEP_TITLE_CHARS} characters"
                )));
            }
            Ok(RunPlanStep {
                title,
                status: step.status,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let in_progress = plan
        .iter()
        .filter(|step| step.status == RunPlanStepStatus::InProgress)
        .count();
    if in_progress > 1 {
        return Err(AppError::Validation(
            "at most one step may be in_progress".into(),
        ));
    }
    Ok(plan)
}

#[async_trait]
impl TypedTool for UpdatePlanTool {
    type Args = UpdatePlanArgs;
    type Output = String;

    fn name(&self) -> &str {
        "update_plan"
    }

    fn action_scope(&self, _args: &serde_json::Value) -> crate::ActionScope {
        crate::ActionScope::Conversation
    }

    fn prompt_guide(&self) -> Option<&str> {
        Some("When a request takes more than one action, first work out what it needs and call `update_plan` with 2 to 6 short action titles in the user's language (such as `Read the chat code`), the first one `in_progress`. As you work, call it again with the whole plan: mark a step `done` when it is finished and the next one `in_progress` before you start it, and add, drop or rename steps when the work changes. The user sees only the title of the step in progress as your status, so keep titles short and concrete. Skip the plan for a quick answer or a single step.")
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin("update_plan", ToolCategory::Runtime)
    }

    fn description(&self) -> &str {
        "Keep a short step plan for the current request. Send the whole plan every call: steps in order, each with a short action title in the user's language and a status (`pending`, `in_progress`, `done`), at most one `in_progress`. The user sees only the title of the step in progress as your status, never the plan."
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let plan = validate_plan(args.steps)?;
        let run_id = ctx
            .run_id
            .as_deref()
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| AppError::Agent("update_plan requires an active run".into()))?;
        let stored = RunStore::new(self.pool.clone())
            .set_plan(run_id, &plan)
            .await?;
        if !stored {
            return Err(AppError::Agent("the run has already finished".into()));
        }
        if let (Some(notifier), Some(conversation_id)) =
            (&self.commit_notifier, ctx.conversation_id.as_deref())
        {
            notifier.notify_conversation(conversation_id);
        }
        let done = plan
            .iter()
            .filter(|step| step.status == RunPlanStepStatus::Done)
            .count();
        Ok(json!({"status": "updated", "steps": plan.len(), "done": done}).to_string())
    }
}

#[cfg(test)]
#[path = "update_plan_tests.rs"]
mod tests;
