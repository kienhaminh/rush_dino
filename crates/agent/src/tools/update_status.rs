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

/// Maximum characters allowed for a live status text update.
pub const MAX_STATUS_TEXT_CHARS: usize = 80;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateStatusArgs {
    /// Short active status phrase in the user's language, 1 to 80 characters.
    #[schemars(length(min = 1, max = 80))]
    pub text: String,
}

/// Lightweight core tool for updating the bot's live status text during a run.
/// Persists a single `in_progress` step on the active run so Desktop renders it immediately
/// without posting a message to the transcript.
pub struct UpdateStatusTool {
    pool: Arc<SqlitePool>,
    commit_notifier: Option<Arc<crate::ConversationCommitNotifier>>,
}

impl UpdateStatusTool {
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

/// Normalizes whitespace and checks that `raw` is within 1..=80 characters.
pub fn validate_status_text(raw: &str) -> Result<String> {
    let text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let len = text.chars().count();
    if len == 0 || len > MAX_STATUS_TEXT_CHARS {
        return Err(AppError::Validation(format!(
            "text must have 1 to {MAX_STATUS_TEXT_CHARS} characters"
        )));
    }
    Ok(text)
}

#[async_trait]
impl TypedTool for UpdateStatusTool {
    type Args = UpdateStatusArgs;
    type Output = String;

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::UPDATE_STATUS;

    fn action_scope(&self, _args: &serde_json::Value) -> crate::ActionScope {
        crate::ActionScope::Conversation
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Runtime)
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let text = validate_status_text(&args.text)?;
        let run_id = ctx
            .run_id
            .as_deref()
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| AppError::Agent("update_status requires an active run".into()))?;
        let step = [RunPlanStep {
            title: text.clone(),
            status: RunPlanStepStatus::InProgress,
        }];
        let stored = RunStore::new(self.pool.clone())
            .set_plan(run_id, &step)
            .await?;
        if !stored {
            return Err(AppError::Agent("the run has already finished".into()));
        }
        if let (Some(notifier), Some(conversation_id)) =
            (&self.commit_notifier, ctx.conversation_id.as_deref())
        {
            notifier.notify_conversation(conversation_id);
        }
        Ok(json!({"status": "updated", "text": text}).to_string())
    }
}

#[cfg(test)]
#[path = "update_status_tests.rs"]
mod tests;
