//! A shell command is judged before it runs, by Jev when it answers and else by the detector;
//! a command judged risky waits for the user's OK, asked in the chat with Main.
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use chrono::Utc;
use rushdino_common::{error::RefusalKind, jev::JevClient, AppError, Result};
use rushdino_security::shell_danger::{
    background_process_control, dangerous, plain, plain_without_contents,
};
use uuid::Uuid;

use crate::{
    agent_progress::humanize_agent_name,
    approval_review::{ReviewInput, ReviewOutcome, Reviewer},
    system_broker::{
        InputFieldOption, InputFieldSpec, InputFieldType, InputRequest, InputRequestKind,
        InputRequestPayload, InputRequestSpec, InputRequestStatus, SharedSystemBroker,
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
    /// Whether shell commands run in the fence (ADR 0018); without it each one waits for the user
    /// unless it is plainly read-only and reads no file contents.
    sandbox: bool,
    reviewer: Option<Arc<Reviewer>>,
}

/// Authorization selected by trusted run admission, with the original task snapshot when available.
pub enum GuardPolicy<'a> {
    Standard,
    AutoReview { task: Option<&'a str> },
    FullAccess,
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
        Self::new_with_reviewer(broker, jev, secrets, home, sandbox, None)
    }

    pub fn new_with_reviewer(
        broker: SharedSystemBroker,
        jev: Option<Arc<JevClient>>,
        secrets: Vec<String>,
        home: PathBuf,
        sandbox: bool,
        reviewer: Option<Arc<Reviewer>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            broker,
            jev: jev.map(|client| (client, ExcerptRedactor::new(secrets, JEV_EXCERPT_BYTES))),
            home,
            sandbox,
            reviewer,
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
    /// asks unless it is plainly read-only and reads no file contents, since nothing would stop it
    /// reading the runtime's credentials. Errors carry what the model is told.
    pub async fn authorize(
        &self,
        agent: &str,
        chat: Option<&Chat>,
        command: &str,
        workspace: Option<&Path>,
    ) -> Result<()> {
        self.authorize_with_policy(GuardPolicy::Standard, agent, chat, command, workspace)
            .await
    }

    pub async fn authorize_with_policy(
        &self,
        policy: GuardPolicy<'_>,
        agent: &str,
        chat: Option<&Chat>,
        command: &str,
        workspace: Option<&Path>,
    ) -> Result<()> {
        self.authorize_launch(policy, agent, chat, command, workspace, workspace, None)
            .await
    }

    /// Authorize the resolved launch, including its effective write scope.
    #[allow(clippy::too_many_arguments)]
    pub async fn authorize_launch(
        &self,
        policy: GuardPolicy<'_>,
        agent: &str,
        chat: Option<&Chat>,
        command: &str,
        workspace: Option<&Path>,
        cwd: Option<&Path>,
        fence: Option<&crate::seatbelt::Fence>,
    ) -> Result<()> {
        let task = match policy {
            GuardPolicy::Standard => None,
            GuardPolicy::FullAccess => return Ok(()),
            GuardPolicy::AutoReview { task } => {
                let task = task.filter(|task| !task.trim().is_empty());
                if task.is_none() || self.reviewer.is_none() {
                    return Err(AppError::Validation(
                        "automatic approval review is unavailable".into(),
                    ));
                }
                task
            }
        };
        let flagged = dangerous(command);
        // The server judges the command a background process runs when it starts (ADR 0060).
        let quick = if self.sandbox {
            plain(command)
        } else {
            plain_without_contents(command)
        };
        if (flagged.is_none() && quick) || background_process_control(command) {
            return Ok(());
        }
        let reason = if self.sandbox {
            match self.jev_risk(command, flagged, cwd.or(workspace)).await {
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
        if let Some(task) = task {
            let cwd = cwd
                .or(workspace)
                .or(Some(&self.home))
                .and_then(Path::to_str)
                .ok_or_else(|| {
                    AppError::Validation("automatic approval review is unavailable".into())
                })?;
            let workspace = workspace.unwrap_or(&self.home).to_str().ok_or_else(|| {
                AppError::Validation("automatic approval review is unavailable".into())
            })?;
            let reviewer = self.reviewer.as_ref().expect("reviewer checked above");
            let scope = match fence {
                Some(fence) => {
                    let writable: Option<Vec<_>> =
                        fence.writable.iter().map(|path| path.to_str()).collect();
                    let protected: Option<Vec<_>> =
                        fence.protected.iter().map(|path| path.to_str()).collect();
                    format!("Writes allowed: {}; protected from reads and writes: {}; reads elsewhere and network allowed", writable.ok_or_else(|| AppError::Validation("automatic approval review is unavailable".into()))?.join(", "), protected.ok_or_else(|| AppError::Validation("automatic approval review is unavailable".into()))?.join(", "))
                }
                None => "Unconfined: filesystem reads and writes and network allowed".to_owned(),
            };
            return match reviewer.review(&ReviewInput { task, command, workspace, cwd, scope: &scope, reason }).await {
                ReviewOutcome::Allow { .. } => Ok(()),
                ReviewOutcome::Deny { .. } => Err(AppError::Refused {
                    kind: RefusalKind::Invalid,
                    code: REVIEW_REJECTED,
                    message: "The independent reviewer did not allow this command. It did not run; do not retry it another way.".into(),
                }),
                ReviewOutcome::Unavailable => Err(AppError::Validation("automatic approval review is unavailable".into())),
            };
        }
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
            Some("deny") | None => "The user did not allow this command. It did not run. Tell the user they declined it; do not retry it another way.".to_owned(),
            Some(instead) => format!("The user did not allow this command and answered: {instead}"),
        };
        // A refusal, not a tool failure: the trace records the user's rejection.
        Err(AppError::Refused {
            kind: RefusalKind::Invalid,
            code: APPROVAL_REJECTED,
            message,
        })
    }
}

/// The refusal code of a command the user did not allow.
pub const APPROVAL_REJECTED: &str = "approval_rejected";
pub const REVIEW_REJECTED: &str = "review_rejected";

#[cfg(test)]
#[path = "danger_tests.rs"]
mod tests;
