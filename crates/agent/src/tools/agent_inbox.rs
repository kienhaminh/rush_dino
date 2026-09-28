//! Tool for inter-agent messaging — send messages and check inbox.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use crate::{
    agent_manager::AgentManager,
    agent_message_store::{AgentMessageState, AgentMessageStore},
    tool_registry::Tool,
    tools::bash::current_tool_execution_context,
};

pub struct AgentInboxTool {
    store: Arc<AgentMessageStore>,
    agent_manager: Arc<AgentManager>,
}

impl AgentInboxTool {
    pub fn new(store: Arc<AgentMessageStore>, agent_manager: Arc<AgentManager>) -> Self {
        Self {
            store,
            agent_manager,
        }
    }
}

#[async_trait]
impl Tool for AgentInboxTool {
    fn name(&self) -> &str {
        "agent_inbox"
    }

    fn description(&self) -> &str {
        "Send messages to other agents or check your inbox. \
         Use action 'send' to message another agent by name. \
         Use action 'check' to see unread messages in your inbox."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["send", "check"],
                    "description": "Action to perform: 'send' a message or 'check' inbox"
                },
                "to": {
                    "type": "string",
                    "description": "Target agent name (required for 'send' action)"
                },
                "content": {
                    "type": "string",
                    "description": "Message content (required for 'send' action)"
                },
                "from": {
                    "type": "string",
                    "description": "Optional identity assertion; must match the executing agent"
                }
            },
            "required": ["action"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("action is required".to_owned()))?;
        let context = current_tool_execution_context().ok_or_else(|| {
            AppError::Validation("agent_inbox requires a trusted agent context".into())
        })?;
        let from = context.actor_id.as_str();
        if from.is_empty() || (from != "main" && self.agent_manager.get(from).is_none()) {
            return Err(AppError::Validation(
                "agent_inbox requires a known runtime identity".into(),
            ));
        }
        if let Some(asserted) = args.get("from") {
            if asserted.as_str() != Some(from) {
                return Err(AppError::Validation(
                    "from must match the executing agent".into(),
                ));
            }
        }

        match action {
            "send" => {
                let to = args.get("to").and_then(Value::as_str).ok_or_else(|| {
                    AppError::Validation("to is required for send action".to_owned())
                })?;
                let content = args.get("content").and_then(Value::as_str).ok_or_else(|| {
                    AppError::Validation("content is required for send action".to_owned())
                })?;

                if content.trim().is_empty() {
                    return Err(AppError::Validation("content must not be empty".into()));
                }
                let target = self
                    .agent_manager
                    .get(to)
                    .ok_or_else(|| AppError::Validation(format!("unknown agent: {to}")))?;
                let initial_state = if target.inbox_enabled {
                    AgentMessageState::Pending
                } else {
                    AgentMessageState::Processed
                };

                let msg = self
                    .store
                    .send(from, to, content, initial_state, None)
                    .await?;
                let status = if initial_state == AgentMessageState::Pending {
                    "queued"
                } else {
                    "sent"
                };
                Ok(format!("Message {status} to {} (id: {})", to, msg.id))
            }
            "check" => {
                let messages = self.store.inbox(from, true).await?;
                if messages.is_empty() {
                    return Ok("No unread messages.".to_owned());
                }

                for msg in &messages {
                    self.store.mark_read(&msg.id).await?;
                }

                let mut output = format!("{} unread message(s):\n\n", messages.len());
                for msg in &messages {
                    output.push_str(&format!(
                        "From: {}\nTime: {}\nState: {}\n{}\n---\n",
                        msg.from_agent,
                        msg.created_at,
                        msg.state.as_str(),
                        msg.content
                    ));
                }
                Ok(output)
            }
            _ => Err(AppError::Validation(format!("unknown action: {action}"))),
        }
    }
}
