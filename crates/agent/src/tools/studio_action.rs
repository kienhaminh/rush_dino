use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use crate::{
    studios::{actions::StudioActionGate, StudioSession, StudioStore},
    tool_registry::Tool,
    tools::bash::current_tool_execution_context,
};

/// Reads the state of the Studio this session belongs to and calls the
/// actions its app declares (ADR 0035). Refused in any other conversation.
pub struct StudioActionTool {
    studios: StudioStore,
    gate: Arc<StudioActionGate>,
}

impl StudioActionTool {
    pub fn new(studios: StudioStore, gate: Arc<StudioActionGate>) -> Self {
        Self { studios, gate }
    }

    async fn session(&self) -> Result<StudioSession> {
        let conversation = current_tool_execution_context().and_then(|ctx| {
            ctx.root_chat
                .map(|root| root.conversation_id)
                .or(ctx.conversation_id)
        });
        let session = match conversation {
            Some(conversation) => self.studios.session_by_conversation(&conversation).await?,
            None => None,
        };
        session.ok_or_else(|| {
            AppError::Validation(
                "studio_action works only in a Studio session, the chat of an open Studio".into(),
            )
        })
    }
}

#[async_trait]
impl Tool for StudioActionTool {
    fn name(&self) -> &str {
        "studio_action"
    }

    fn description(&self) -> &str {
        "Work in the Studio this chat belongs to. `list` returns the Studio, its active \
         revision, whether the operator has it open, the actions its app declares with their \
         input schemas, and the state summary the app last published. `call` {name, input} \
         runs a declared action in the open app and returns its result; it fails with \
         studio_unavailable when the Studio is closed. To change the app itself, use the \
         `studio` tool."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["list", "call"]},
                "name": {"type": "string", "description": "A declared Studio action."},
                "input": {"type": "object", "description": "Input matching the action's schema."}
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("action is required".into()))?;
        let session = self.session().await?;
        let (revision, manifest) = self.studios.active_manifest(&session.studio_id).await?;
        let result = match action {
            "list" => json!({
                "studio": session.studio_id,
                "name": manifest.name,
                "project": session.project_id,
                "revision": revision,
                "open": self.gate.is_open(&session.conversation_id),
                "actions": manifest.actions,
                "state": session.state,
                "stateRevision": session.state_revision,
                "stateUpdatedAt": session.state_updated_at,
            }),
            "call" => {
                let name = args
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| AppError::Validation("name is required".into()))?;
                if manifest.action(name).is_none() {
                    return Err(AppError::Validation(format!(
                        "Studio {} revision {revision} declares no action {name}",
                        session.studio_id
                    )));
                }
                let input = args
                    .get("input")
                    .filter(|input| input.is_object())
                    .cloned()
                    .ok_or_else(|| AppError::Validation("input must be an object".into()))?;
                let value = self
                    .gate
                    .call(&session.conversation_id, name, input)
                    .await?;
                json!({"result": value})
            }
            other => return Err(AppError::Validation(format!("unknown action {other}"))),
        };
        Ok(result.to_string())
    }
}

#[cfg(test)]
#[path = "studio_action_tests.rs"]
mod tests;
