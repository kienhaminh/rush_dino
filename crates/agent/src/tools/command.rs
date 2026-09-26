//! Structured adapter for documented RushDino commands.
use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_common::{
    commands::{CommandError, CommandResult, PROTOCOL_VERSION},
    AppError, Result,
};

use crate::{
    system_broker::{CommandCallContext, SharedSystemBroker},
    tool_registry::Tool,
    tools::{bash::current_tool_execution_context, plan::current_tool_call_id},
};

const FIELDS: [&str; 4] = ["commandId", "contractVersion", "arguments", "requestId"];

pub struct CommandTool {
    broker: SharedSystemBroker,
}

impl CommandTool {
    pub fn new(broker: SharedSystemBroker) -> Self {
        Self { broker }
    }
}

#[async_trait]
impl Tool for CommandTool {
    fn name(&self) -> &str {
        "command"
    }

    fn description(&self) -> &str {
        "Run a documented RushDino command by canonical id and contract version; returns a JSON result envelope. \
         Discover first: {\"commandId\":\"catalog.list\",\"contractVersion\":1,\"arguments\":{}} lists scopes with executable commands, \
         {\"scope\":\"<scope>\"} lists a scope's commands, and catalog.describe with {\"commandId\":\"<id>\"} returns inputs, effects, preconditions and completion signals. \
         Only commands listed as available can run; a description never grants permission."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "commandId": {"type": "string", "description": "Canonical id, e.g. catalog.list"},
                "contractVersion": {"type": "integer", "minimum": 1},
                "arguments": {"type": "object"},
                "requestId": {"type": "string", "description": "Reuse only to retry the same request"}
            },
            "required": ["commandId", "contractVersion"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let context = current_tool_execution_context().ok_or_else(|| {
            AppError::Validation("command requires a trusted run context".to_owned())
        })?;
        let run_id = context
            .run_id
            .ok_or_else(|| AppError::Validation("command requires a trusted run ID".to_owned()))?;
        let tool_call_id = current_tool_call_id().ok_or_else(|| {
            AppError::Validation("command requires a provider tool-call identity".to_owned())
        })?;
        let envelope = match args.as_object() {
            Some(object) if object.keys().all(|key| FIELDS.contains(&key.as_str())) => {
                let request = json!({
                    "protocolVersion": PROTOCOL_VERSION,
                    "commandId": object.get("commandId"),
                    "contractVersion": object.get("contractVersion"),
                    "requestId": object
                        .get("requestId")
                        .cloned()
                        .unwrap_or_else(|| json!(uuid::Uuid::new_v4().to_string())),
                    "arguments": object.get("arguments").cloned().unwrap_or_else(|| json!({})),
                });
                let context = CommandCallContext {
                    run_id,
                    conversation_id: context.conversation_id,
                    tool_call_id,
                    delegated: context.delegation_depth > 0,
                };
                self.broker.command(context, request).await?
            }
            _ => serde_json::to_value(CommandResult::failed(
                args["commandId"].as_str().map(str::to_owned),
                None,
                None,
                CommandError::invalid(format!("command takes only {}", FIELDS.join(", "))),
            ))
            .map_err(|error| AppError::Agent(error.to_string()))?,
        };
        serde_json::to_string(&envelope)
            .map_err(|error| AppError::Agent(format!("could not encode command result: {error}")))
    }
}
