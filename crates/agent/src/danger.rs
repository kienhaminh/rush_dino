//! A shell command is judged before it runs, by Jev when it answers and else by the detector;
//! a command judged risky waits for the user's OK, asked in the chat with Main.
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use async_trait::async_trait;
use chrono::Utc;
use rushdino_common::{error::RefusalKind, jev::JevClient, AppError, Result};
use rushdino_security::shell_danger::{dangerous, plain};
use serde_json::Value;
use uuid::Uuid;

use crate::{
    agent_progress::humanize_agent_name,
    system_broker::{
        Approval, InputFieldOption, InputFieldSpec, InputFieldType, InputRequest, InputRequestKind,
        InputRequestPayload, InputRequestSpec, InputRequestStatus, SharedSystemBroker,
        ToolPermission,
    },
    tools::bash::ToolExecutionContext,
    tracing::redact::ExcerptRedactor,
};

const JEV_BUDGET: Duration = Duration::from_secs(2);
/// The score from which Jev rates a command risky.
pub const JEV_RISK: f64 = 0.5;
/// The lower bar for a command the detector also flagged: two signals, so a middling score counts.
pub const JEV_RISK_FLAGGED: f64 = 0.3;
const JEV_REASON: &str = "looks like it could do harm that cannot be undone";
const UNFENCED_REASON: &str = "runs without the shell sandbox, which is unavailable here";
const JEV_EXCERPT_BYTES: usize = 4000;

/// The score from which Jev's rating of a command makes it wait for the user.
pub fn bar(flagged: Option<&str>) -> f64 {
    if flagged.is_some() {
        JEV_RISK_FLAGGED
    } else {
        JEV_RISK
    }
}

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
    /// The workspace of an agent that has none of its own.
    home: PathBuf,
    /// Whether shell commands run in the Seatbelt fence; without it each one that is not plainly
    /// read-only waits for the user.
    sandbox: bool,
}

impl Guard {
    /// With `jev`, every command goes to Jev with `secrets` redacted; `home` is the workspace of an
    /// agent that has none of its own.
    pub fn new(
        broker: SharedSystemBroker,
        jev: Option<Arc<JevClient>>,
        secrets: Vec<String>,
        home: PathBuf,
        sandbox: bool,
    ) -> Arc<Self> {
        Arc::new(Self {
            broker,
            jev: jev.map(|client| (client, ExcerptRedactor::new(secrets, JEV_EXCERPT_BYTES))),
            home,
            sandbox,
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
        let workspace = redactor.redact(&workspace.unwrap_or(&self.home).display().to_string());
        let asked = client.command_risk(&command, Some(&workspace), flagged);
        match tokio::time::timeout(JEV_BUDGET, asked).await {
            Ok(Ok(risk)) => {
                let excerpt: String = command.chars().take(200).collect();
                tracing::info!(risk, ?flagged, command = %excerpt, "Jev judged a shell command");
                Some(risk)
            }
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

    /// Jev, when it answers, says whether the command is risky; without an answer the detector's
    /// flag does. A risky command asks the user, any other runs; without the sandbox every command
    /// that is not plainly read-only asks. Errors carry what the model is told.
    pub async fn authorize(
        &self,
        agent: &str,
        chat: Option<&Chat>,
        command: &str,
        workspace: Option<&Path>,
    ) -> Result<()> {
        let flagged = dangerous(command);
        if flagged.is_none() && plain(command) {
            return Ok(());
        }
        let reason = if self.sandbox {
            match self.jev_risk(command, flagged, workspace).await {
                Some(risk) if risk >= bar(flagged) => Some(flagged.unwrap_or(JEV_REASON)),
                Some(_) => None,
                None => flagged,
            }
        } else {
            Some(flagged.unwrap_or(UNFENCED_REASON))
        };
        let Some(reason) = reason else {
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
                        version: 1,
                        columns: 1,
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
                            section: None,
                            visible_when: None,
                        }],
                        sections: Vec::new(),
                    },
                    approval: Some(Approval {
                        scope: crate::project_scope::current(),
                    }),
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
        let message = match decision.as_deref() {
            Some("allow") => return Ok(()),
            Some("deny") | None => "The user did not allow this command.".to_owned(),
            Some(instead) => format!("The user did not allow this command and answered: {instead}"),
        };
        // A refusal, not a tool failure: the user's answer is recorded as a rejection.
        Err(AppError::Refused {
            kind: RefusalKind::Invalid,
            code: APPROVAL_REJECTED,
            message,
        })
    }
}

/// The refusal code of a command the user did not allow.
pub const APPROVAL_REJECTED: &str = "approval_rejected";

/// Asks about the dangerous `Bash` calls of a coding agent; its other tools run.
pub struct ShellPermission {
    guard: Arc<Guard>,
    agent: String,
    chat: Option<Chat>,
    workspace: PathBuf,
    /// The Project scope of the turn that built this; the agent's callbacks run outside it.
    scope: Option<crate::project_scope::ProjectScope>,
}

impl ShellPermission {
    /// `workspace` is where the coding agent works.
    pub fn for_context(
        guard: Arc<Guard>,
        context: Option<&ToolExecutionContext>,
        workspace: PathBuf,
    ) -> Arc<Self> {
        Arc::new(Self {
            guard,
            agent: context.map_or_else(|| "main".to_owned(), |ctx| ctx.actor_id.clone()),
            chat: context.and_then(Chat::of),
            workspace,
            scope: crate::project_scope::current(),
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
        let asked = self.guard.authorize(
            &self.agent,
            self.chat.as_ref(),
            command,
            Some(&self.workspace),
        );
        crate::project_scope::within(self.scope.clone(), asked)
            .await
            .map_err(|error| error.to_string())
    }
}
