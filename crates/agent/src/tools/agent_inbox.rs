//! The `agent_inbox` tool: a thin wrapper over [`TeamInbox`].
use std::sync::Arc;

use async_trait::async_trait;
use rushdino_common::Result;
use serde_json::{json, Value};

use crate::{
    agent_manager::AgentManager, agent_message_store::AgentMessageStore, team_inbox::TeamInbox,
    tool_registry::Tool,
};

pub struct AgentInboxTool(TeamInbox);

impl AgentInboxTool {
    pub fn new(store: Arc<AgentMessageStore>, agent_manager: Arc<AgentManager>) -> Self {
        Self(TeamInbox::new(store, agent_manager))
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
         Your answer to an inbox message already goes back to its sender; \
         send only a deliverable, a blocking question or new work, never an acknowledgement. \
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
        self.0.run(args).await
    }
}
