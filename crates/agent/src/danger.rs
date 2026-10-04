//! A dangerous shell command waits for the user's OK, asked in the chat with Main.
use std::sync::Arc;

use async_trait::async_trait;
use chrono::Utc;
use rushdino_common::{AppError, Result};
use rushdino_security::shell_danger::dangerous;
use serde_json::Value;
use uuid::Uuid;

use crate::{
    agent_progress::humanize_agent_name,
    system_broker::{
        InputFieldOption, InputFieldSpec, InputFieldType, InputRequest, InputRequestKind,
        InputRequestPayload, InputRequestSpec, InputRequestStatus, SharedSystemBroker,
        ToolPermission,
    },
    tools::bash::ToolExecutionContext,
};

/// Where an agent's questions are asked: the chat of the run it acts for.
#[derive(Debug, Clone)]
pub struct Chat {
    pub session_id: String,
    pub conversation_id: String,
    pub run_id: Option<String>,
}

impl Chat {
    pub fn of(context: &ToolExecutionContext) -> Option<Self> {
        let (session_id, conversation_id) = match &context.root_chat {
            Some(root) => (root.session_id.clone(), root.conversation_id.clone()),
            None => (context.session_id.clone(), context.conversation_id.clone()?),
        };
        Some(Self {
            session_id: session_id.unwrap_or_else(|| conversation_id.clone()),
            conversation_id,
            run_id: context.run_id.clone().or(context.root_run_id.clone()),
        })
    }
}

/// Lets a safe command run; asks about a dangerous one. Errors carry what the model is told.
pub async fn authorize(
    broker: &SharedSystemBroker,
    agent: &str,
    chat: Option<&Chat>,
    command: &str,
) -> Result<()> {
    let Some(reason) = dangerous(command) else {
        return Ok(());
    };
    let Some(chat) = chat else {
        return Err(AppError::Agent(format!(
            "This command {reason} and needs the user's OK, but there is no chat to ask in."
        )));
    };
    let name = humanize_agent_name(agent);
    let option = |label: &str, value: &str| InputFieldOption {
        label: label.to_owned(),
        value: value.to_owned(),
    };
    let result = broker
        .request_user_input(InputRequest {
            request_id: Uuid::new_v4().to_string(),
            session_id: chat.session_id.clone(),
            conversation_id: chat.conversation_id.clone(),
            run_id: chat.run_id.clone(),
            payload: InputRequestPayload {
                spec: InputRequestSpec {
                    kind: InputRequestKind::Question,
                    title: format!("{name} wants to run a risky command"),
                    description: Some(format!(
                        "{}\n\nNeeds your OK because it {reason}.",
                        command.chars().take(600).collect::<String>()
                    )),
                    submit_label: None,
                    cancel_label: Some("Deny".to_owned()),
                    fields: vec![InputFieldSpec {
                        name: "decision".to_owned(),
                        label: "Decision".to_owned(),
                        description: None,
                        field_type: InputFieldType::Select,
                        required: true,
                        placeholder: None,
                        default_value: None,
                        min: None,
                        max: None,
                        min_length: None,
                        max_length: None,
                        options: vec![option("Allow", "allow"), option("Deny", "deny")],
                    }],
                },
            },
            created_at: Utc::now().to_rfc3339(),
        })
        .await?;
    let decision = match (result.status, result.values) {
        (InputRequestStatus::Submitted, Some(values)) => {
            values["decision"].as_str().map(str::to_owned)
        }
        _ => None,
    };
    match decision.as_deref() {
        Some("allow") => Ok(()),
        Some("deny") | None => Err(AppError::Agent(
            "The user did not allow this command.".to_owned(),
        )),
        Some(instead) => Err(AppError::Agent(format!(
            "The user did not allow this command and answered: {instead}"
        ))),
    }
}

/// Asks about the dangerous `Bash` calls of a coding agent; its other tools run.
pub struct ShellPermission {
    pub broker: SharedSystemBroker,
    pub agent: String,
    pub chat: Option<Chat>,
}

impl ShellPermission {
    pub fn for_context(
        broker: SharedSystemBroker,
        context: Option<&ToolExecutionContext>,
    ) -> Arc<Self> {
        Arc::new(Self {
            broker,
            agent: context.map_or_else(|| "main".to_owned(), |ctx| ctx.actor_id.clone()),
            chat: context.and_then(Chat::of),
        })
    }
}

#[async_trait]
impl ToolPermission for ShellPermission {
    async fn decide(&self, tool: &str, input: &Value) -> std::result::Result<(), String> {
        if tool != "Bash" {
            return Ok(());
        }
        let command = input["command"].as_str().unwrap_or_default();
        authorize(&self.broker, &self.agent, self.chat.as_ref(), command)
            .await
            .map_err(|error| error.to_string())
    }
}
