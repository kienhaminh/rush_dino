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
#[serde(rename_all = "snake_case")]
pub enum MessageKindArg {
    Request,
    Handoff,
    Question,
    Deliverable,
    ReviewRequest,
    Blocker,
}

impl MessageKindArg {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Request => "request",
            Self::Handoff => "handoff",
            Self::Question => "question",
            Self::Deliverable => "deliverable",
            Self::ReviewRequest => "review_request",
            Self::Blocker => "blocker",
        }
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct MessageAgentArgs {
    /// Target agent id (e.g. 'researcher', 'pocket-rex', or 'main')
    pub to: String,
    /// Clear task brief, handoff note, question, or deliverable
    pub content: String,
    /// Message intent: request (default), handoff, question, deliverable, review_request, or blocker
    pub kind: Option<MessageKindArg>,
    /// Concrete proof of work the recipient must include before reporting done
    pub expected_proof: Option<String>,
    /// Additional task-specific boundaries or scope limits
    pub boundaries: Option<String>,
    /// Optional artifact paths or shared record IDs relevant to this message
    #[serde(default)]
    pub artifact_refs: Vec<String>,
}

/// Unified actor messaging tool: sends a structured asynchronous message to a teammate or `main`.
pub struct MessageAgentTool {
    inbox: TeamInbox,
}

impl MessageAgentTool {
    pub fn new(store: Arc<AgentMessageStore>, agent_manager: Arc<AgentManager>) -> Self {
        Self {
            inbox: TeamInbox::new(store, agent_manager),
        }
    }
}

#[async_trait]
impl TypedTool for MessageAgentTool {
    type Args = MessageAgentArgs;
    type Output = String;

    fn name(&self) -> &str {
        "message_agent"
    }

    fn action_scope(&self, _args: &serde_json::Value) -> crate::ActionScope {
        crate::ActionScope::Conversation
    }

    fn prompt_guide(&self) -> Option<&str> {
        Some("Coordinate bots via `message_agent` with clear scope and expected proof, then synthesize results into one clear answer.")
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin("message_agent", ToolCategory::Agents).with_concurrency_safe(true)
    }

    fn description(&self) -> &str {
        "Send a structured message to a teammate (or `main`) in their inbox. \
         Teammates wake up automatically, execute in their own workspace, and reply back when finished."
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let result = self
            .inbox
            .send_message(
                ctx,
                SendAgentMessageInput {
                    to: args.to,
                    content: args.content,
                    kind: args.kind.map(|k| k.as_str().to_owned()),
                    expected_proof: args.expected_proof,
                    boundaries: args.boundaries,
                    artifact_refs: args.artifact_refs,
                },
            )
            .await?;

        Ok(json!({
            "message_id": result.message.id,
            "mission_id": result.message.mission_id,
            "to": result.message.to_agent,
            "kind": result.message.kind,
            "status": result.status,
            "blocked_reason": result.blocked_reason,
        })
        .to_string())
    }
}
