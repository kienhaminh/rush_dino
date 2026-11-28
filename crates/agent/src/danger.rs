//! A shell command is judged before it runs, by Jev when it answers and else by the detector;
//! a command judged risky waits for the user's OK, asked in the chat with Main.
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU8, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use chrono::Utc;
use rushdino_common::{error::RefusalKind, jev::JevClient, AppError, Result};
use rushdino_security::shell_danger::{
    background_process_control, dangerous_in_scope, has_shell_substitution, plain,
    plain_without_contents, WorkspaceScope,
};
use uuid::Uuid;

use crate::{
    agent_progress::humanize_agent_name,
    approval_review::{ReviewFailure, ReviewInput, ReviewOutcome, Reviewer, Verdict},
    system_broker::{
        InputFieldOption, InputFieldSpec, InputFieldType, InputRequest, InputRequestKind,
        InputRequestPayload, InputRequestSpec, InputRequestStatus, SharedSystemBroker,
        ShellApprovalDetails,
    },
    runtime_context::ToolExecutionContext,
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
            run_id: if crate::approval_checkpoint::current().is_some() {
                context.root_run_id.clone().or(context.run_id.clone())
            } else {
                context.run_id.clone().or(context.root_run_id.clone())
            },
        })
    }
}

/// Decides which shell commands need the user's OK and asks.
pub struct Guard {
    pub broker: SharedSystemBroker,
    jev: Option<(Arc<JevClient>, ExcerptRedactor)>,
    /// The workspace of an agent that has none of its own.
    home: PathBuf,
    /// Whether this host can fence shell commands (ADR 0018); without the fence each one waits
    /// for the user unless it is plainly read-only and reads no file contents.
    sandbox: bool,
    reviewer: Option<Arc<Reviewer>>,
    permission_policy: Arc<AtomicU8>,
    /// The operator's Sandbox switch; off, commands run unfenced without reverting fence-less hosts' strict fallback.
    sandbox_switch: Arc<std::sync::atomic::AtomicBool>,
    /// Per-conversation in-memory grants created by `"Allow for this session"`.
    session_grants: Mutex<HashMap<String, HashSet<String>>>,
}

/// Authorization selected by trusted run admission, with the original task snapshot when available.
#[derive(Clone, Copy)]
pub enum GuardPolicy<'a> {
    Standard,
    AutoReview { task: Option<&'a str> },
    FullAccess,
}

impl<'a> GuardPolicy<'a> {
    pub fn from_snapshot(policy: crate::caller::PermissionPolicy, task: Option<&'a str>) -> Self {
        match policy {
            crate::caller::PermissionPolicy::Standard => Self::Standard,
            crate::caller::PermissionPolicy::AutoReview => Self::AutoReview { task },
            crate::caller::PermissionPolicy::FullAccess => Self::FullAccess,
        }
    }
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
        Self::new_with_reviewer_and_policy(
            broker,
            jev,
            secrets,
            home,
            sandbox,
            reviewer,
            Arc::new(AtomicU8::new(0)),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new_with_reviewer_and_policy(
        broker: SharedSystemBroker,
        jev: Option<Arc<JevClient>>,
        secrets: Vec<String>,
        home: PathBuf,
        sandbox: bool,
        reviewer: Option<Arc<Reviewer>>,
        permission_policy: Arc<AtomicU8>,
    ) -> Arc<Self> {
        Self::new_with_switches(
            broker,
            jev,
            secrets,
            home,
            sandbox,
            reviewer,
            permission_policy,
            Arc::new(std::sync::atomic::AtomicBool::new(true)),
        )
    }

    /// Like `new_with_reviewer_and_policy`, following the operator's Sandbox switch too.
    #[allow(clippy::too_many_arguments)]
    pub fn new_with_switches(
        broker: SharedSystemBroker,
        jev: Option<Arc<JevClient>>,
        secrets: Vec<String>,
        home: PathBuf,
        sandbox: bool,
        reviewer: Option<Arc<Reviewer>>,
        permission_policy: Arc<AtomicU8>,
        sandbox_switch: Arc<std::sync::atomic::AtomicBool>,
    ) -> Arc<Self> {
        Arc::new(Self {
            broker,
            jev: jev.map(|client| (client, ExcerptRedactor::new(secrets, JEV_EXCERPT_BYTES))),
            home,
            sandbox,
            reviewer,
            permission_policy,
            sandbox_switch,
            session_grants: Mutex::new(HashMap::new()),
        })
    }

    pub fn has_session_grant(&self, conversation_id: &str, key: &str) -> bool {
        self.session_grants
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(conversation_id)
            .is_some_and(|keys| keys.contains(key))
    }

    pub fn record_session_grant(&self, conversation_id: &str, key: &str) {
        self.session_grants
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(conversation_id.to_owned())
            .or_default()
            .insert(key.to_owned());
    }

    pub fn clear_session_grants(&self, conversation_id: &str) {
        self.session_grants
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(conversation_id);
    }

    /// Whether the next shell command runs in the fence: the host has one and Sandbox is on.
    pub fn sandboxed(&self) -> bool {
        self.sandbox && self.sandbox_switch.load(Ordering::SeqCst)
    }

    /// Snapshot the operator's policy for a shell launch.
    pub fn policy(&self) -> crate::caller::PermissionPolicy {
        match self.permission_policy.load(Ordering::SeqCst) {
            1 => crate::caller::PermissionPolicy::AutoReview,
            2 => crate::caller::PermissionPolicy::FullAccess,
            _ => crate::caller::PermissionPolicy::Standard,
        }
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
        self.authorize_with_policy(
            GuardPolicy::from_snapshot(self.policy(), None),
            agent,
            chat,
            command,
            workspace,
        )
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
    /// Enforce `approve` bot oversight for mutating file writes/edits and external MCP calls
    /// under `Standard` and `AutoReview` policies.
    pub async fn authorize_tool_action(
        &self,
        chat: Option<&Chat>,
        agent: &str,
        oversight: Option<crate::agent_manager::OversightLevel>,
        action_summary: &str,
        reason: &str,
    ) -> Result<()> {
        if self.policy() == crate::caller::PermissionPolicy::FullAccess {
            return Ok(());
        }
        if oversight != Some(crate::agent_manager::OversightLevel::Approve) {
            return Ok(());
        }
        self.prompt_operator_approval(
            chat,
            agent,
            None,
            action_summary,
            reason,
            "action",
            "approve_oversight",
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn prompt_operator_approval(
        &self,
        chat: Option<&Chat>,
        agent: &str,
        approval: Option<ShellApprovalDetails>,
        summary: &str,
        reason: &str,
        noun: &str,
        grant_key: &str,
    ) -> Result<()> {
        if let Some(chat) = chat {
            if self.has_session_grant(&chat.conversation_id, grant_key) {
                return Ok(());
            }
        }
        let Some(chat) = chat else {
            return Err(AppError::Agent(format!(
                "This {noun} {reason} and needs the user's OK, but there is no chat to ask in."
            )));
        };
        let explanation = format!("Needs your OK because it {reason}.");
        let description = format!("{summary}\n{explanation}");
        let description = if description.chars().count() <= 1024 {
            description
        } else {
            explanation
        };
        let name = humanize_agent_name(agent);
        let title = format!("{name} needs your approval");
        let option = |label: &str, value: &str| InputFieldOption {
            label: label.to_owned(),
            value: value.to_owned(),
        };
        let result = self
            .broker
            .request_shell_approval(InputRequest {
                request_id: Uuid::new_v4().to_string(),
                session_id: chat.session_id.clone(),
                conversation_id: chat.conversation_id.clone(),
                run_id: chat.run_id.clone(),
                payload: InputRequestPayload {
                    approval,
                    spec: InputRequestSpec {
                        version: 1,
                        columns: 1,
                        kind: InputRequestKind::Question,
                        title,
                        description: Some(description),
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
                            options: vec![
                                option("Allow", "allow"),
                                option("Allow for this session", "allow_session"),
                                option("Deny", "deny"),
                            ],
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
            Some("allow_session") => {
                self.record_session_grant(&chat.conversation_id, grant_key);
                return Ok(());
            }
            Some("deny") | None => format!("The user did not allow this {noun}. It did not run. Tell the user they declined this attempt; do not bypass or retry under the same authorization. A later explicit operator grant for the resolved action requires a new normal approval check."),
            Some(instead) => format!("The user did not allow this {noun} and answered: {instead}"),
        };
        Err(AppError::Refused {
            kind: RefusalKind::Invalid,
            code: APPROVAL_REJECTED,
            message,
        })
    }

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
        self.authorize_launch_with_oversight(
            policy, agent, chat, command, workspace, cwd, fence, false,
        )
        .await
    }

    /// Authorize the resolved launch, optionally enforcing `approve` bot oversight
    /// under `Standard` and `AutoReview` policies.
    #[allow(clippy::too_many_arguments)]
    pub async fn authorize_launch_with_oversight(
        &self,
        policy: GuardPolicy<'_>,
        agent: &str,
        chat: Option<&Chat>,
        command: &str,
        workspace: Option<&Path>,
        cwd: Option<&Path>,
        fence: Option<&crate::seatbelt::Fence>,
        strict_approve: bool,
    ) -> Result<()> {
        let host_unfenced = !self.sandbox;
        self.judge_launch(
            policy,
            agent,
            chat,
            command,
            workspace,
            cwd,
            fence,
            strict_approve,
            host_unfenced,
        )
        .await
    }

    /// Like `authorize_launch_with_oversight`, for a launch the broker already prepared: if the
    /// host has no fence, or the operator kept Sandbox ON yet the launch has no fence, judge it as
    /// host-unfenced; if the operator explicitly switched Sandbox OFF on a fence-capable host,
    /// keep standard danger-detector review without prompting on every routine command.
    #[allow(clippy::too_many_arguments)]
    pub async fn authorize_prepared_launch(
        &self,
        policy: GuardPolicy<'_>,
        agent: &str,
        chat: Option<&Chat>,
        command: &str,
        workspace: Option<&Path>,
        cwd: Option<&Path>,
        fence: Option<&crate::seatbelt::Fence>,
        strict_approve: bool,
    ) -> Result<()> {
        let host_unfenced = !self.sandbox || (self.sandbox_switch.load(Ordering::SeqCst) && fence.is_none());
        self.judge_launch(
            policy,
            agent,
            chat,
            command,
            workspace,
            cwd,
            fence,
            strict_approve,
            host_unfenced,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn judge_launch(
        &self,
        policy: GuardPolicy<'_>,
        agent: &str,
        chat: Option<&Chat>,
        command: &str,
        workspace: Option<&Path>,
        cwd: Option<&Path>,
        fence: Option<&crate::seatbelt::Fence>,
        strict_approve: bool,
        host_unfenced: bool,
    ) -> Result<()> {
        if let Some(mut checkpoint) = crate::approval_checkpoint::current() {
            let launch = serde_json::json!({"command":command,"workspace":workspace,"cwd":cwd,"scope":fence.map(|f| format!("{:?}|{:?}", f.writable, f.protected))});
            if let Some(request) = checkpoint.get("resume_request").cloned() {
                if checkpoint["launch"] != launch {
                    return Err(AppError::Validation(
                        "The approved shell scope changed after restart; the command did not run"
                            .into(),
                    ));
                }
                let request: InputRequest =
                    serde_json::from_value(request).map_err(|e| AppError::Agent(e.to_string()))?;
                let result = self.broker.request_shell_approval(request).await?;
                if let Some(mut current) = crate::approval_checkpoint::current() {
                    current
                        .as_object_mut()
                        .expect("checkpoint envelope")
                        .remove("resume_request");
                    crate::approval_checkpoint::update(current);
                }
                return match result
                    .values
                    .as_ref()
                    .and_then(|v| v["decision"].as_str())
                    .filter(|_| result.status == InputRequestStatus::Submitted)
                {
                    Some("allow") => Ok(()),
                    Some("allow_session") => {
                        if let Some(chat) = chat {
                            self.record_session_grant(&chat.conversation_id, "approve_oversight");
                        }
                        Ok(())
                    }
                    _ => Err(AppError::Refused {
                        kind: RefusalKind::Invalid,
                        code: APPROVAL_REJECTED,
                        message: "The user did not allow this command. It did not run.".into(),
                    }),
                };
            }
            checkpoint["launch"] = launch;
            crate::approval_checkpoint::update(checkpoint);
        }
        let task = match policy {
            GuardPolicy::FullAccess => return Ok(()),
            GuardPolicy::Standard => None,
            GuardPolicy::AutoReview { task } => task,
        };
        let worktree_fenced = crate::runtime_context::current_tool_execution_context()
            .is_some_and(|ctx| ctx.workspace_fenced);
        let scope = workspace.map(|workspace| WorkspaceScope {
            workspace,
            cwd: cwd.unwrap_or(workspace),
            worktree_fenced,
        });
        let flagged = dangerous_in_scope(command, scope);
        // The server judges the command a background process runs when it starts (ADR 0060).
        let quick = if host_unfenced {
            plain_without_contents(command)
        } else {
            plain(command)
        };
        if (flagged.is_none() && quick) || background_process_control(command) {
            return Ok(());
        }
        if strict_approve {
            let reason = flagged.unwrap_or("belongs to a bot with approve oversight");
            let approval_cwd = cwd
                .or(workspace)
                .unwrap_or(&self.home)
                .to_str()
                .ok_or_else(|| {
                    AppError::Validation("Cannot display the shell working directory exactly".into())
                })?;
            return self
                .prompt_operator_approval(
                    chat,
                    agent,
                    Some(ShellApprovalDetails {
                        command: command.to_owned(),
                        cwd: approval_cwd.to_owned(),
                        summary: None,
                    }),
                    &format!("{command}\n\nWorking directory: {approval_cwd}"),
                    reason,
                    "command",
                    flagged.unwrap_or("approve_oversight"),
                )
                .await;
        }
        let reason = if !host_unfenced && matches!(policy, GuardPolicy::AutoReview { .. }) {
            flagged.or_else(|| {
                has_shell_substitution(command).then_some("uses shell command substitution")
            })
        } else if !host_unfenced {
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
        let mut automatic_uncertain = false;
        if matches!(policy, GuardPolicy::AutoReview { .. }) {
            let task = task.unwrap_or("");
            let cwd = cwd
                .or(workspace)
                .unwrap_or(&self.home)
                .to_str()
                .unwrap_or("");
            let workspace = workspace.unwrap_or(&self.home).to_str().unwrap_or("");
            let reviewer = self
                .reviewer
                .as_ref()
                .ok_or_else(|| review_failure(ReviewFailure::Unavailable))?;
            let scope = match fence {
                Some(fence) => {
                    let writable: Option<Vec<_>> =
                        fence.writable.iter().map(|path| path.to_str()).collect();
                    let protected: Option<Vec<_>> =
                        fence.protected.iter().map(|path| path.to_str()).collect();
                    writable.zip(protected).map(|(mut writable, mut protected)| {
                        writable.sort_unstable(); writable.dedup();
                        protected.sort_unstable(); protected.dedup();
                        let aliases: Vec<_> = [("/var", "/private/var"), ("/tmp", "/private/tmp")].into_iter()
                            .filter(|(alias, target)| std::fs::canonicalize(alias).ok().zip(std::fs::canonicalize(target).ok()).is_some_and(|(a,b)| a == b))
                            .map(|(alias,target)| serde_json::json!({"alias":alias,"canonical":target})).collect();
                        serde_json::json!({"sandbox":"confined","writable_roots":writable,"protected_paths":protected,"reads_elsewhere":true,"network":true,"verified_path_aliases":aliases}).to_string()
                    }).unwrap_or_default()
                }
                None => serde_json::json!({"sandbox":"unconfined","filesystem":"unrestricted","network":true}).to_string(),
            };
            match reviewer.review(&ReviewInput { agent, run_id: chat.and_then(|chat| chat.run_id.as_deref()), task, command, workspace, cwd, scope: &scope, reason }).await {
                ReviewOutcome::Completed(assessment) => match assessment.outcome {
                    Verdict::Allow => return Ok(()),
                    Verdict::NeedsApproval => {
                        automatic_uncertain = true;
                    },
                    Verdict::Deny => return Err(AppError::Refused {
                        kind: RefusalKind::Invalid,
                        code: REVIEW_REJECTED,
                        message: format!("The independent reviewer denied this attempt: {}. The command did not run. Do not bypass this verdict or retry under the same authorization. If the operator later explicitly grants new authorization for the resolved action, submit it through normal review again; a new grant is not an automatic allow.", assessment.rationale),
                    }),
                },
                ReviewOutcome::Failed(failure) => return Err(review_failure(failure)),
            }
        }
        if let Some(chat) = chat {
            if self.has_session_grant(&chat.conversation_id, reason) {
                return Ok(());
            }
        }
        let Some(chat) = chat else {
            return Err(AppError::Agent(format!(
                "This command {reason} and needs the user's OK, but there is no chat to ask in."
            )));
        };
        let approval_cwd = cwd
            .or(workspace)
            .unwrap_or(&self.home)
            .to_str()
            .ok_or_else(|| {
                AppError::Validation("Cannot display the shell working directory exactly".into())
            })?;
        let explanation = if automatic_uncertain {
            "Automatic review is uncertain. Review and approve this exact action.".to_owned()
        } else {
            format!("Needs your OK because it {reason}.")
        };
        let description = format!("{command}\n\nWorking directory: {approval_cwd}\n{explanation}");
        let description = if description.chars().count() <= 1024 {
            description
        } else {
            explanation
        };
        let name = humanize_agent_name(agent);
        let title = if automatic_uncertain {
            format!("{name} needs your approval")
        } else {
            format!("{name} wants to run a risky command")
        };
        let option = |label: &str, value: &str| InputFieldOption {
            label: label.to_owned(),
            value: value.to_owned(),
        };
        let result = self
            .broker
            .request_shell_approval(InputRequest {
                request_id: Uuid::new_v4().to_string(),
                session_id: chat.session_id.clone(),
                conversation_id: chat.conversation_id.clone(),
                run_id: chat.run_id.clone(),
                payload: InputRequestPayload {
                    approval: Some(ShellApprovalDetails {
                        command: command.to_owned(),
                        cwd: approval_cwd.to_owned(),
                        summary: None,
                    }),
                    spec: InputRequestSpec {
                        version: 1,
                        columns: 1,
                        kind: InputRequestKind::Question,
                        title,
                        description: Some(description),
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
                            options: vec![
                                option("Allow", "allow"),
                                option("Allow for this session", "allow_session"),
                                option("Deny", "deny"),
                            ],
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
            Some("allow_session") => {
                self.record_session_grant(&chat.conversation_id, reason);
                return Ok(());
            }
            Some("deny") | None => "The user did not allow this command. It did not run. Tell the user they declined this attempt; do not bypass or retry under the same authorization. A later explicit operator grant for the resolved action requires a new normal approval check.".to_owned(),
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

fn review_failure(failure: ReviewFailure) -> AppError {
    AppError::Refused {
        kind: RefusalKind::Invalid,
        code: REVIEW_FAILED,
        message: format!("Automatic approval review could not complete ({}). This is a review failure, not a finding that the command is unsafe. The command did not run. Resolve the failure or ask the user for guidance; do not bypass review.", failure.code()),
    }
}

/// The refusal code of a command the user did not allow.
pub const APPROVAL_REJECTED: &str = "approval_rejected";
pub const REVIEW_REJECTED: &str = "review_rejected";
pub const REVIEW_FAILED: &str = "review_failed";

#[cfg(test)]
#[path = "danger_tests.rs"]
mod tests;
