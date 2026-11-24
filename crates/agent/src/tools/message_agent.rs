use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use crate::{
    agent_manager::AgentManager,
    agent_message_store::AgentMessageStore,
    team_inbox::{SendAgentMessageInput, TeamInbox, VALID_MESSAGE_KINDS},
    tool_registry::Tool,
};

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
impl Tool for MessageAgentTool {
    fn name(&self) -> &str {
        "message_agent"
    }

    fn concurrency_safe(&self) -> bool {
        true
    }

    fn description(&self) -> &str {
        "Send a structured message to a teammate (or `main`) in their inbox. \
         Teammates wake up automatically, execute in their own workspace, and reply back when finished."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "to": {
                    "type": "string",
                    "description": "Target agent id (e.g. 'researcher', 'pocket-rex', or 'main')"
                },
                "content": {
                    "type": "string",
                    "description": "Clear task brief, handoff note, question, or deliverable"
                },
                "kind": {
                    "type": "string",
                    "enum": VALID_MESSAGE_KINDS,
                    "description": "Message intent: request (default), handoff, question, deliverable, review_request, or blocker"
                },
                "model_tier": {
                    "type": "string",
                    "enum": ["fast", "balanced", "deep"],
                    "description": "Main-only capability tier for this message: fast (default), balanced, or deep"
                },
                "expected_proof": {
                    "type": "string",
                    "description": "Concrete proof of work the recipient must include before reporting done"
                },
                "boundaries": {
                    "type": "string",
                    "description": "Additional task-specific anti-jobs or scope limits"
                },
                "oversight_override": {
                    "type": "string",
                    "enum": ["hand_over", "review", "approve"],
                    "description": "Optional stricter oversight level for this task; may only tighten, never loosen"
                },
                "artifact_refs": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Optional artifact paths or shared record IDs relevant to this message"
                }
            },
            "required": ["to", "content"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let to = args
            .get("to")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("to is required".to_owned()))?
            .to_owned();
        let content = args
            .get("content")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("content is required".to_owned()))?
            .to_owned();
        let artifact_refs = match args.get("artifact_refs") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(items)) => items
                .iter()
                .map(|item| {
                    item.as_str().map(str::to_owned).ok_or_else(|| {
                        AppError::Validation("artifact_refs entries must be strings".to_owned())
                    })
                })
                .collect::<Result<Vec<_>>>()?,
            Some(_) => {
                return Err(AppError::Validation(
                    "artifact_refs must be an array of strings".to_owned(),
                ));
            }
        };

        let result = self
            .inbox
            .send_message(SendAgentMessageInput {
                to,
                content,
                kind: args.get("kind").and_then(Value::as_str).map(str::to_owned),
                model_tier: args
                    .get("model_tier")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                expected_proof: args
                    .get("expected_proof")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                boundaries: args
                    .get("boundaries")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                oversight_override: args
                    .get("oversight_override")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                artifact_refs,
            })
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
