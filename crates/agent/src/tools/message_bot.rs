use std::sync::Arc;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use rushdino_common::Result;

use crate::{
    agent_manager::AgentManager,
    agent_message_store::AgentMessageStore,
    team_inbox::{SendAgentMessageInput, TeamInbox},
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MessageBotArgs {
    /// Teammate's bot_id from bot_search. The address 'main' also selects Main.
    pub to: String,
    /// Question or information to share
    pub content: String,
    /// Optional artifact paths or shared record IDs relevant to this message
    #[serde(default)]
    pub artifact_refs: Vec<String>,
}

/// Unified actor messaging tool: sends a structured asynchronous message to a teammate or `main`.
pub struct MessageBotTool {
    inbox: TeamInbox,
}

impl MessageBotTool {
    pub fn new(store: Arc<AgentMessageStore>, agent_manager: Arc<AgentManager>) -> Self {
        Self {
            inbox: TeamInbox::new(store, agent_manager),
        }
    }
}

#[async_trait]
impl TypedTool for MessageBotTool {
    type Args = MessageBotArgs;
    type Output = String;

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::MESSAGE_BOT;

    fn action_scope(&self, _args: &serde_json::Value) -> crate::ActionScope {
        crate::ActionScope::Conversation
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Agents).with_concurrency_safe(true)
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let result = self
            .inbox
            .send_message(
                ctx,
                SendAgentMessageInput {
                    to: args.to,
                    content: args.content,
                    artifact_refs: args.artifact_refs,
                },
            )
            .await?;

        Ok(json!({
            "message_id": result.message.id,
            "to": result.message.to_agent,
            "kind": result.message.kind,
            "status": result.status,
            "blocked_reason": result.blocked_reason,
        })
        .to_string())
    }
}
