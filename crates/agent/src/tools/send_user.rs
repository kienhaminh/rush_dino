use std::sync::Arc;

use crate::{
    engine::present_message::PresentMessageResult,
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};
use async_trait::async_trait;
use rushdino_common::Result;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use sqlx::SqlitePool;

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
    /// Progress or answer message sent directly to the user.
    #[schemars(length(min = 1, max = 20000))]
    pub text: String,
    /// Optional compact YAML string describing a native UI card attached to this message (with
    /// optional `title` and `state`, plus `blocks` array of native nodes such as `kpi`, `slider`,
    /// `toggle`, `tabs`, `segmented`, `table`, `chart`, `diagram`, `card`, `callout`, `button`,
    /// `text`, `badge`, `progress`, `accordion`, `grid`, `row`, `stack`, `divider`).
    #[serde(default)]
    #[schemars(length(min = 1, max = 65536))]
    pub ui: Option<String>,
    /// `true` when this message is your final answer: your turn ends right after it is sent.
    /// Leave it out for an acknowledgement or progress update and keep working.
    #[serde(default, rename = "final")]
    pub is_final: bool,
}

#[async_trait]
impl TypedTool for SendUserTool {
    type Args = SendUserArgs;
    type Output = String;

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::SEND_USER;

    /// A group turn speaks in the group, with its answer or `group_chat` `send_message`. What
    /// it sent here would stay in the bot's own transcript, which nobody reads.
    fn offered(&self, ctx: &ToolContext) -> bool {
        ctx.trigger != crate::runtime_context::RunTrigger::Heartbeat
            && !ctx
                .conversation_id
                .as_deref()
                .is_some_and(|id| crate::groups::wakes::group_of_conversation(id).is_some())
    }

    fn action_scope(&self, _args: &serde_json::Value) -> crate::ActionScope {
        crate::ActionScope::Conversation
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Messaging)
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        if ctx.trigger == crate::runtime_context::RunTrigger::Heartbeat {
            return Err(rushdino_common::AppError::Conflict(
                "Return the heartbeat result for notification review.".into(),
            ));
        }
        if args.is_final {
            if let Some(run) = ctx.run_id.as_deref() {
                if crate::tasks::TaskStore::new(self.pool.clone())
                    .has_task_reply(run)
                    .await?
                {
                    return Err(rushdino_common::AppError::Conflict(
                        "The Board will deliver this result. End the turn.".into(),
                    ));
                }
            }
        }
        let ui_widget = match args.ui.as_deref() {
            Some(yaml) => Some(crate::tools::render_ui::build_ui_widget_from_yaml(
                yaml, &args.text,
            )?),
            None => None,
        };
        let sent = crate::bot_messages::send(
            self.pool.as_ref(),
            ctx,
            &args.text,
            ui_widget,
            args.is_final,
        )
        .await?;
        if let Some(notifier) = &self.commit_notifier {
            notifier.notify_conversation(&sent.conversation_id);
        }
        let output = if args.is_final {
            json!({"message_id": sent.id, "status": "sent", "final": true, "note": "Your turn ends now; do not write anything more."})
        } else {
            json!({"message_id": sent.id, "status": "sent"})
        }
        .to_string();
        PresentMessageResult::with_output(output, sent.content).encode()
    }
}
#[cfg(test)]
#[path = "send_user_tests.rs"]
mod tests;
