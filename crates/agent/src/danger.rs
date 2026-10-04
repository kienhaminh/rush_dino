//! A shell command is judged before it runs: by Jev when it answers, else by the detector,
//! which asks the user in the chat with Main.
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use async_trait::async_trait;
use chrono::Utc;
use rushdino_common::{jev::JevClient, AppError, Result};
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
    tracing::redact::ExcerptRedactor,
};

const JEV_BUDGET: Duration = Duration::from_secs(2);
const JEV_RISK: f64 = 0.5;
const JEV_REASON: &str = "looks like it could do harm that cannot be undone";
const JEV_EXCERPT_BYTES: usize = 4000;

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

/// Decides which shell commands need the user's OK and asks.
pub struct Guard {
    pub broker: SharedSystemBroker,
    jev: Option<(Arc<JevClient>, ExcerptRedactor)>,
}

impl Guard {
    /// With `jev`, every command goes to Jev with `secrets` redacted.
    pub fn new(
        broker: SharedSystemBroker,
        jev: Option<Arc<JevClient>>,
        secrets: Vec<String>,
    ) -> Arc<Self> {
        Arc::new(Self {
            broker,
            jev: jev.map(|client| (client, ExcerptRedactor::new(secrets, JEV_EXCERPT_BYTES))),
        })
    }

    /// Jev's chance that `command` does lasting harm; none when it cannot say in time.
    async fn jev_risk(
        &self,
        command: &str,
        flagged: Option<&str>,
        workspace: Option<&Path>,
    ) -> Option<f64> {
        let (client, redactor) = self.jev.as_ref()?;
        let command = redactor.redact(command);
        let workspace = workspace.map(|path| redactor.redact(&path.display().to_string()));
        let risk = client.command_risk(&command, workspace.as_deref(), flagged);
        match tokio::time::timeout(JEV_BUDGET, risk).await {
            Ok(Ok(risk)) => Some(risk),
            Ok(Err(error)) => {
                tracing::warn!(%error, "Jev could not judge a shell command");
                None
            }
            Err(_) => {
                tracing::warn!("Jev took too long to judge a shell command");
                None
            }
        }
    }

    /// Jev, when it answers, decides. Without an answer the detector decides: a flagged command
    /// asks the user, any other runs. Errors carry what the model is told.
    pub async fn authorize(
        &self,
        agent: &str,
        chat: Option<&Chat>,
        command: &str,
        workspace: Option<&Path>,
    ) -> Result<()> {
        let flagged = dangerous(command);
        if let Some(risk) = self.jev_risk(command, flagged, workspace).await {
            return if risk >= JEV_RISK {
                Err(AppError::Agent(format!(
                    "Blocked: this command {JEV_REASON}. Do not run it; use a safer way or tell the user what you need."
                )))
            } else {
                Ok(())
            };
        }
        let Some(reason) = flagged else {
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
        let result = self
            .broker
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
}

/// Asks about the dangerous `Bash` calls of a coding agent; its other tools run.
pub struct ShellPermission {
    guard: Arc<Guard>,
    agent: String,
    chat: Option<Chat>,
    workspace: Option<PathBuf>,
}

impl ShellPermission {
    pub fn for_context(guard: Arc<Guard>, context: Option<&ToolExecutionContext>) -> Arc<Self> {
        Arc::new(Self {
            guard,
            agent: context.map_or_else(|| "main".to_owned(), |ctx| ctx.actor_id.clone()),
            chat: context.and_then(Chat::of),
            workspace: context.and_then(|ctx| ctx.workspace_override.clone()),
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
        self.guard
            .authorize(
                &self.agent,
                self.chat.as_ref(),
                command,
                self.workspace.as_deref(),
            )
            .await
            .map_err(|error| error.to_string())
    }
}
