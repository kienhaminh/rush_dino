use std::sync::Arc;

use crate::{
    caller::Turn,
    engine::present_message::PresentMessageResult,
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};
use async_trait::async_trait;
use chrono::Utc;
use rushdino_common::{AppError, Result, RichContent};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use sqlx::SqlitePool;
use uuid::Uuid;

pub struct SendUserTool {
    pool: Arc<SqlitePool>,
    commit_notifier: Option<Arc<crate::ConversationCommitNotifier>>,
}
impl SendUserTool {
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

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SendUserArgs {
    /// Progress or answer message sent directly to the user (1 to 20000 characters).
    #[schemars(length(min = 1, max = 20000))]
    pub text: String,
    /// `true` when this message is your final answer: your turn ends right after it is sent.
    /// Leave it out for an acknowledgement or progress update and keep working.
    #[serde(default, rename = "final")]
    pub is_final: bool,
}

#[async_trait]
impl TypedTool for SendUserTool {
    type Args = SendUserArgs;
    type Output = String;

    fn name(&self) -> &str {
        "send_user"
    }

    fn action_scope(&self, _args: &serde_json::Value) -> crate::ActionScope {
        crate::ActionScope::Conversation
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin("send_user", ToolCategory::Messaging)
    }

    fn description(&self) -> &str {
        "Send text directly to the user in the active conversation: a brief acknowledgement, a meaningful progress update or blocker, or your answer. For Telegram photos and videos, use channel_send with media and an optional caption. Set `final: true` on a text answer to end your turn after it is sent."
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        if crate::agent_loops::is_provisional_context(ctx) {
            return Err(AppError::Agent(
                "send_user is unavailable during a routine run; return the final result instead"
                    .into(),
            ));
        }
        let text = args.text.trim();
        if text.is_empty() || text.chars().count() > 20000 {
            return Err(AppError::Validation(
                "text must contain 1 to 20000 characters".into(),
            ));
        }
        if ctx.turn == Turn::Background || ctx.delegation_depth != 0 {
            return Err(AppError::Agent(
                "send_user is not available in background sessions".into(),
            ));
        }
        let routine_run = ctx
            .conversation_id
            .as_deref()
            .is_some_and(|id| id.starts_with("routine:"));
        let conversation_id = ctx
            .root_chat
            .as_ref()
            .filter(|_| routine_run)
            .map(|root| root.conversation_id.as_str())
            .or(ctx.conversation_id.as_deref())
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| AppError::Agent("send_user requires a conversation".into()))?;
        let run_id = ctx
            .run_id
            .as_deref()
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| AppError::Agent("send_user requires an active run".into()))?;
        let id = format!("send_user:{run_id}:{}", Uuid::new_v4());
        let mut rich_content = RichContent::from_markdown(text);
        let mut notification = std::borrow::Cow::Borrowed(text);
        if args.is_final {
            if let Some(links) = ctx.source_reads.cite(&mut rich_content) {
                // Notification delivery reconciles by reparsing the exact published Markdown.
                // An unfinished fence can absorb the footer. The rendered fallback closes it.
                let markdown = format!("{text}\n\n{links}");
                let mut parsed = RichContent::from_markdown(&markdown);
                notification = if ctx.source_reads.cite(&mut parsed).is_none() {
                    std::borrow::Cow::Owned(markdown)
                } else {
                    std::borrow::Cow::Owned(rich_content.fallback_text)
                };
                rich_content = RichContent::from_markdown(notification.as_ref());
            }
        }
        let inserted = sqlx::query(
            "INSERT INTO user_notifications(id,conversation_id,run_id,kind,text,created_at) \
             SELECT ?,?,?,'progress',?,? WHERE EXISTS(SELECT 1 FROM runtime_runs WHERE id=? \
             AND abort_requested=0 AND state NOT IN ('completed','failed','aborted')) \
             AND (?=0 OR EXISTS(SELECT 1 FROM conversations WHERE id=? AND owner_id='local' AND source IN ('desktop','session','desktop_peer') AND archived_at IS NULL))",
        )
        .bind(&id)
        .bind(conversation_id)
        .bind(run_id)
        .bind(notification.as_ref())
        .bind(Utc::now().to_rfc3339())
        .bind(run_id)
        .bind(routine_run && ctx.root_chat.is_some())
        .bind(conversation_id)
        .execute(self.pool.as_ref())
        .await?;
        if inserted.rows_affected() == 0 {
            return Err(AppError::Agent(
                "run aborted before message publication".into(),
            ));
        }
        if let Some(notifier) = &self.commit_notifier {
            notifier.notify_conversation(conversation_id);
        }
        let output = if args.is_final {
            json!({"message_id": id, "status": "sent", "final": true, "note": "Your turn ends now; do not write anything more."})
        } else {
            json!({"message_id": id, "status": "sent"})
        }
        .to_string();
        PresentMessageResult::with_output(output, rich_content).encode()
    }
}
#[cfg(test)]
#[path = "send_message_tests.rs"]
mod tests;
