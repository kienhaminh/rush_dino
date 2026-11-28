use std::{path::Path, sync::atomic::Ordering};

use rushdino_common::{error::RefusalKind, AppError, Result};
use rushdino_security::shell_danger::{
    background_process_control, dangerous_in_scope, has_shell_substitution, plain,
    plain_without_contents, WorkspaceScope,
};

use crate::{
    approval_review::{ReviewFailure, ReviewInput, ReviewOutcome, Verdict},
    system_broker::{InputRequest, InputRequestStatus, ShellApprovalDetails},
};

use super::{
    bar,
    prompt::{ApprovalPrompt, JEV_REASON},
    Chat, Guard, GuardPolicy, APPROVAL_REJECTED, JEV_BUDGET, REVIEW_FAILED, REVIEW_REJECTED,
};

const UNFENCED_REASON: &str = "runs without the shell sandbox, which is unavailable here";

impl Guard {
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
            ApprovalPrompt {
                approval: None,
                summary: action_summary.to_owned(),
                reason,
                explanation: format!("Needs your OK because it {reason}."),
                title_suffix: "needs your approval",
                noun: "action",
                grant_key: "approve_oversight",
            },
        )
        .await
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
        let host_unfenced =
            !self.sandbox || (self.sandbox_switch.load(Ordering::SeqCst) && fence.is_none());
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
                    ApprovalPrompt {
                        approval: Some(ShellApprovalDetails {
                            command: command.to_owned(),
                            cwd: approval_cwd.to_owned(),
                            summary: None,
                        }),
                        summary: format!("{command}\n\nWorking directory: {approval_cwd}"),
                        reason,
                        explanation: format!("Needs your OK because it {reason}."),
                        title_suffix: "needs your approval",
                        noun: "command",
                        grant_key: flagged.unwrap_or("approve_oversight"),
                    },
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
                    }
                    Verdict::Deny => return Err(AppError::Refused {
                        kind: RefusalKind::Invalid,
                        code: REVIEW_REJECTED,
                        message: format!("The independent reviewer denied this attempt: {}. The command did not run. Do not bypass this verdict or retry under the same authorization. If the operator later explicitly grants new authorization for the resolved action, submit it through normal review again; a new grant is not an automatic allow.", assessment.rationale),
                    }),
                },
                ReviewOutcome::Failed(failure) => return Err(review_failure(failure)),
            }
        }
        let approval_cwd = if chat.is_some_and(|c| self.has_session_grant(&c.conversation_id, reason)) {
            return Ok(());
        } else if chat.is_some() {
            cwd.or(workspace)
                .unwrap_or(&self.home)
                .to_str()
                .ok_or_else(|| {
                    AppError::Validation("Cannot display the shell working directory exactly".into())
                })?
        } else {
            return Err(AppError::Agent(format!(
                "This command {reason} and needs the user's OK, but there is no chat to ask in."
            )));
        };
        let explanation = if automatic_uncertain {
            "Automatic review is uncertain. Review and approve this exact action.".to_owned()
        } else {
            format!("Needs your OK because it {reason}.")
        };
        let title_suffix = if automatic_uncertain {
            "needs your approval"
        } else {
            "wants to run a risky command"
        };
        self.prompt_operator_approval(
            chat,
            agent,
            ApprovalPrompt {
                approval: Some(ShellApprovalDetails {
                    command: command.to_owned(),
                    cwd: approval_cwd.to_owned(),
                    summary: None,
                }),
                summary: format!("{command}\n\nWorking directory: {approval_cwd}"),
                reason,
                explanation,
                title_suffix,
                noun: "command",
                grant_key: reason,
            },
        )
        .await
    }
}

fn review_failure(failure: ReviewFailure) -> AppError {
    AppError::Refused {
        kind: RefusalKind::Invalid,
        code: REVIEW_FAILED,
        message: format!("Automatic approval review could not complete ({}). This is a review failure, not a finding that the command is unsafe. The command did not run. Resolve the failure or ask the user for guidance; do not bypass review.", failure.code()),
    }
}
