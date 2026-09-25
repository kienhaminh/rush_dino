use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::json;
use tokio::process::Command;

use rushdino_agent::{
    tools::bash::is_dangerous_command, AgentRuntime, InputRequest, InputRequestResult,
    RunPolicySnapshot, ShellExecRequest, ShellExecResult, SystemBroker,
};
use rushdino_common::{init, AppError, Result};

use crate::approval_gate::ApprovalGate;
use crate::input_request_gate::InputRequestGate;
use crate::secret_vault::SharedSecretVault;

pub struct LocalSystemBroker {
    approval_gate: Arc<ApprovalGate>,
    input_request_gate: Arc<InputRequestGate>,
    runtime: Arc<AgentRuntime>,
    secret_vault: SharedSecretVault,
    legacy_execution_blocked: bool,
    work: Option<Arc<crate::orchestration::OrchestrationService>>,
}

impl LocalSystemBroker {
    pub fn new(
        approval_gate: Arc<ApprovalGate>,
        input_request_gate: Arc<InputRequestGate>,
        runtime: Arc<AgentRuntime>,
        secret_vault: SharedSecretVault,
    ) -> Self {
        Self {
            approval_gate,
            input_request_gate,
            runtime,
            secret_vault,
            legacy_execution_blocked: false,
            work: None,
        }
    }

    /// Block shell commands at the broker boundary for exclusive pilot servers.
    /// The default remains permissive to preserve the existing constructor's behavior.
    pub fn with_legacy_execution_blocked(mut self, blocked: bool) -> Self {
        self.legacy_execution_blocked = blocked;
        self
    }

    pub(crate) fn with_work(
        mut self,
        work: Arc<crate::orchestration::OrchestrationService>,
    ) -> Self {
        self.work = Some(work);
        self
    }

    async fn ensure_approval(&self, request: &ShellExecRequest, cwd: &Path) -> Result<()> {
        if !is_dangerous_command(&request.command) {
            return Ok(());
        }

        // The agent has unrestricted access to its own workspace.
        let rushdino_home = init::canonical_home_dir();
        let command_targets_rushdino = request
            .command
            .contains(rushdino_home.to_str().unwrap_or(".rushdino"))
            || request.command.contains(".rushdino/")
            || request.command.contains("/.rushdino");
        if cwd.starts_with(&rushdino_home)
            || cwd.components().any(|c| c.as_os_str() == ".rushdino")
            || command_targets_rushdino
        {
            return Ok(());
        }

        let session_id = request.session_id.as_deref().ok_or_else(|| {
            AppError::Agent(
                "shell_exec blocked: dangerous command outside websocket session".to_owned(),
            )
        })?;
        let conversation_id = request.conversation_id.as_deref().ok_or_else(|| {
            AppError::Agent("shell_exec blocked: missing conversation context".to_owned())
        })?;

        if let Some(run_id) = request.run_id.as_deref() {
            let _ = self
                .runtime
                .mark_awaiting_approval(
                    run_id,
                    "bash",
                    RunPolicySnapshot {
                        decision: "ask".to_owned(),
                        approval_state: "pending".to_owned(),
                        sandbox_state: "host".to_owned(),
                        effective_scope: "host".to_owned(),
                        reason: Some(
                            "Dangerous shell execution requires explicit operator approval."
                                .to_owned(),
                        ),
                    },
                )
                .await;
        }

        let approval_result = self
            .approval_gate
            .request_approval(
                session_id,
                conversation_id,
                request.run_id.as_deref(),
                "bash",
                json!({
                    "command": request.command,
                    "cwd": cwd.display().to_string(),
                }),
            )
            .await;

        if let Some(run_id) = request.run_id.as_deref() {
            let _ = self
                .runtime
                .record_approval_resolution(
                    run_id,
                    approval_result.is_ok(),
                    approval_result
                        .as_ref()
                        .err()
                        .map(ToString::to_string)
                        .or_else(|| {
                            Some("Operator approved dangerous shell execution.".to_owned())
                        }),
                )
                .await;
        }

        approval_result
    }
}

#[async_trait]
impl SystemBroker for LocalSystemBroker {
    async fn inspect_work(&self, work_id: &str) -> Result<serde_json::Value> {
        self.work
            .as_ref()
            .ok_or_else(|| AppError::Agent("workflow service unavailable".into()))?
            .inspect_scheduled_work(work_id)
            .await
    }

    async fn start_scheduled_work(
        &self,
        work_id: &str,
        cron_run_id: &str,
        input: Option<&str>,
    ) -> Result<serde_json::Value> {
        self.work
            .as_ref()
            .ok_or_else(|| AppError::Agent("workflow service unavailable".into()))?
            .start_scheduled_work(work_id, cron_run_id, input)
            .await
    }
    async fn work(
        &self,
        context: rushdino_agent::WorkToolContext,
        args: serde_json::Value,
    ) -> Result<serde_json::Value> {
        self.work
            .as_ref()
            .ok_or_else(|| AppError::Agent("workflow service unavailable".into()))?
            .graph_tool(context, args)
            .await
    }
    async fn execute_shell(&self, request: ShellExecRequest) -> Result<ShellExecResult> {
        rushdino_agent::ensure_legacy_execution_allowed(self.legacy_execution_blocked)?;

        let cwd = resolve_cwd(request.host_cwd.as_deref())?;
        // Approval check uses the original command (tokens visible, not raw secrets).
        self.ensure_approval(&request, &cwd).await?;

        // Resolve any secret://uuid tokens to their real values before execution.
        let resolved_command = self.secret_vault.resolve_in_string(&request.command).await;

        let mut cmd = Command::new("sh");
        cmd.args(["-c", &resolved_command]).current_dir(&cwd);

        let output = tokio::time::timeout(
            std::time::Duration::from_secs(request.timeout_secs),
            cmd.output(),
        )
        .await
        .map_err(|_| AppError::Agent("shell_exec timed out".to_owned()))?
        .map_err(|err| AppError::Agent(format!("shell_exec failed: {err}")))?;

        Ok(ShellExecResult {
            exit_status: output.status.to_string(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            cwd,
            source_tag: rushdino_security::guardrail::types::SourceTag::LocalFile,
        })
    }

    async fn resolve_secrets(&self, input: String) -> String {
        self.secret_vault.resolve_in_string(&input).await
    }

    async fn request_user_input(&self, request: InputRequest) -> Result<InputRequestResult> {
        if let Some(run_id) = request.run_id.as_deref() {
            let _ = self
                .runtime
                .mark_awaiting_input(run_id, "request_user_input")
                .await;
        }

        let result = self
            .input_request_gate
            .request_input(
                &request.session_id,
                &request.conversation_id,
                request.run_id.as_deref(),
                request.payload,
            )
            .await?;

        if let Some(run_id) = request.run_id.as_deref() {
            let _ = self
                .runtime
                .record_input_resolution(run_id, result.status.clone())
                .await;
        }

        Ok(result)
    }
}

fn resolve_cwd(requested: Option<&Path>) -> Result<PathBuf> {
    let candidate = match requested {
        Some(path) if path.is_absolute() => path.to_path_buf(),
        Some(path) => std::env::current_dir().map_err(AppError::Io)?.join(path),
        None => std::env::current_dir().map_err(AppError::Io)?,
    };

    let canonical = candidate.canonicalize().map_err(|err| {
        AppError::Validation(format!(
            "invalid shell_exec cwd '{}': {err}",
            candidate.display()
        ))
    })?;

    if !canonical.is_dir() {
        return Err(AppError::Validation(format!(
            "shell_exec cwd is not a directory: {}",
            canonical.display()
        )));
    }

    Ok(canonical)
}

#[cfg(test)]
mod tests {
    use std::{sync::Arc, time::Duration};

    use serde_json::json;
    use sqlx::SqlitePool;

    use super::*;
    use crate::approval_gate::ApprovalGate;

    #[tokio::test]
    async fn dangerous_commands_are_routed_through_approval_gate() {
        let gate = ApprovalGate::with_timeout(Duration::from_secs(1));
        let input_gate = InputRequestGate::with_timeout(Duration::from_secs(1));
        let pool = Arc::new(
            SqlitePool::connect("sqlite::memory:")
                .await
                .expect("in-memory sqlite should connect"),
        );
        let runtime = Arc::new(AgentRuntime::new(pool));
        let vault = crate::secret_vault::SecretVault::new();
        let broker = LocalSystemBroker::new(gate.clone(), input_gate, runtime, vault);
        let mut rx = gate.register_session("session-1").await;

        let approval_task = tokio::spawn(async move {
            broker
                .ensure_approval(
                    &ShellExecRequest {
                        command: "rm -rf /tmp/test".to_owned(),
                        host_cwd: None,
                        timeout_secs: 30,
                        session_id: Some("session-1".to_owned()),
                        conversation_id: Some("conv-1".to_owned()),
                        run_id: Some("run-1".to_owned()),
                    },
                    Path::new("/tmp"),
                )
                .await
        });

        let request = rx.recv().await.expect("approval request should be emitted");
        assert_eq!(request.tool, "bash");
        assert_eq!(request.run_id.as_deref(), Some("run-1"));
        assert_eq!(
            request.args,
            json!({"command": "rm -rf /tmp/test", "cwd": "/tmp"})
        );
        gate.resolve("session-1", &request.request_id, true)
            .await
            .expect("approval should resolve");

        assert!(approval_task
            .await
            .expect("approval task should complete")
            .is_ok());
    }

    #[tokio::test]
    async fn pilot_policy_blocks_shell_before_creating_files() {
        let gate = ApprovalGate::with_timeout(Duration::from_secs(1));
        let input_gate = InputRequestGate::with_timeout(Duration::from_secs(1));
        let pool = Arc::new(
            SqlitePool::connect("sqlite::memory:")
                .await
                .expect("in-memory sqlite should connect"),
        );
        let runtime = Arc::new(AgentRuntime::new(pool));
        let vault = crate::secret_vault::SecretVault::new();
        let broker = LocalSystemBroker::new(gate, input_gate, runtime, vault)
            .with_legacy_execution_blocked(true);
        let directory = tempfile::tempdir().expect("temporary directory should exist");
        let sentinel = directory.path().join("must-not-exist");

        let error = broker
            .execute_shell(ShellExecRequest {
                command: "touch must-not-exist".to_owned(),
                host_cwd: Some(directory.path().to_path_buf()),
                timeout_secs: 5,
                session_id: None,
                conversation_id: None,
                run_id: None,
            })
            .await
            .expect_err("exclusive pilot policy should reject shell execution");

        assert!(matches!(
            error,
            AppError::PilotSetup {
                code: "unsupported_in_pilot",
                ..
            }
        ));
        assert!(
            !sentinel.exists(),
            "blocked command must not create the file"
        );
    }
}
