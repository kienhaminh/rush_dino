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
    /// Short single-line status in the user's language, such as `Checking 3 files` (provide either `status` or `steps`, not both).
    #[serde(default)]
    #[schemars(length(min = 1, max = 80))]
    pub status: Option<String>,
    /// The whole plan, every call, in order; at most one step `in_progress` (provide either `status` or `steps`, not both).
    #[serde(default)]
    #[schemars(length(min = 1, max = 10))]
    pub steps: Option<Vec<UpdatePlanStep>>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdatePlanStep {
    /// Short action title in the user's language, such as `Read the presence code`.
    #[schemars(length(min = 1, max = 80))]
    pub title: String,
    /// `in_progress` marks the step you are on now.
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

/// Trims and checks a single status text: non-empty, up to 80 characters.
pub fn validate_status_text(raw: &str) -> Result<String> {
    let text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let len = text.chars().count();
    if len == 0 || len > MAX_STEP_TITLE_CHARS {
        return Err(AppError::Validation(format!(
            "status must have 1 to {MAX_STEP_TITLE_CHARS} characters"
        )));
    }
    Ok(text)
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

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::UPDATE_PLAN;

    fn action_scope(&self, _args: &serde_json::Value) -> crate::ActionScope {
        crate::ActionScope::Conversation
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Runtime)
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let (plan, status_text) = match (args.status, args.steps) {
            (Some(raw), None) => {
                let text = validate_status_text(&raw)?;
                (
                    vec![RunPlanStep {
                        title: text.clone(),
                        status: RunPlanStepStatus::InProgress,
                    }],
                    Some(text),
                )
            }
            (None, Some(steps)) => (validate_plan(steps)?, None),
            _ => {
                return Err(AppError::Validation(
                    "provide exactly one of `status` or `steps`".into(),
                ));
            }
        };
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
        if let Some(text) = status_text {
            Ok(
                json!({"status": "updated", "text": text, "steps": plan.len(), "done": done})
                    .to_string(),
            )
        } else {
            Ok(json!({"status": "updated", "steps": plan.len(), "done": done}).to_string())
        }
    }
}

#[cfg(test)]
#[path = "update_plan_tests.rs"]
mod tests;
