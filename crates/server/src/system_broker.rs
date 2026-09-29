use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::json;
use tokio::process::Command;

use rushdino_agent::{
    tools::bash::is_dangerous_command, AgentRuntime, CodingAgentOutcome, CodingAgentTask,
    InputRequest, InputRequestResult, RunPolicySnapshot, ShellExecRequest, ShellExecResult,
    SystemBroker,
};
use rushdino_common::{init, AppError, Result};

use crate::approval_gate::ApprovalGate;
use crate::coding_agents::{self, CodingAgentProbe, PermissionHandler};
use crate::input_request_gate::InputRequestGate;
use crate::secret_vault::SharedSecretVault;

pub struct LocalSystemBroker {
    approval_gate: Arc<ApprovalGate>,
    input_request_gate: Arc<InputRequestGate>,
    runtime: Arc<AgentRuntime>,
    secret_vault: SharedSecretVault,
    work: Option<Arc<crate::orchestration::OrchestrationService>>,
    commands: Option<Arc<crate::commands::CommandService>>,
    safety: Arc<rushdino_agent::safety::Safety>,
    coding_agents: CodingAgentProbe,
    antigravity_active: tokio::sync::Mutex<()>,
    codex_images: Option<Arc<crate::codex_image_service::CodexImageService>>,
}

impl LocalSystemBroker {
    pub fn new(
        approval_gate: Arc<ApprovalGate>,
        input_request_gate: Arc<InputRequestGate>,
        runtime: Arc<AgentRuntime>,
        secret_vault: SharedSecretVault,
        safety: Arc<rushdino_agent::safety::Safety>,
    ) -> Self {
        Self {
            approval_gate,
            input_request_gate,
            runtime,
            secret_vault,
            work: None,
            commands: None,
            safety,
            coding_agents: CodingAgentProbe::from_config(&Default::default()),
            codex_images: None,
            antigravity_active: tokio::sync::Mutex::new(()),
        }
    }

    pub(crate) fn with_coding_agents(mut self, probe: CodingAgentProbe) -> Self {
        self.coding_agents = probe;
        self
    }

    pub(crate) fn with_codex_images(
        mut self,
        config_path: PathBuf,
        credentials_path: PathBuf,
    ) -> Self {
        self.codex_images = Some(Arc::new(
            crate::codex_image_service::CodexImageService::new(config_path, credentials_path),
        ));
        self
    }

    pub(crate) fn with_plan(
        mut self,
        work: Arc<crate::orchestration::OrchestrationService>,
    ) -> Self {
        self.work = Some(work);
        self
    }

    pub(crate) fn with_commands(mut self, commands: Arc<crate::commands::CommandService>) -> Self {
        self.commands = Some(commands);
        self
    }

    /// Runs bound to a command task have no unrestricted shell or coding
    /// agent; processes go through the confined `exec.process`.
    async fn refuse_command_task(&self, run_id: Option<&str>, tool: &str) -> Result<()> {
        let (Some(commands), Some(run_id)) = (&self.commands, run_id) else {
            return Ok(());
        };
        if commands.run_is_command_task(run_id).await? {
            return Err(AppError::Agent(format!(
                "{tool} is unavailable in a command task. Launch processes with the `command` tool \
                 and exec.process: confined to the task's workspace, with a durable execution handle."
            )));
        }
        Ok(())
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

        gated_approval(
            &self.approval_gate,
            &self.runtime,
            ApprovalScope {
                session_id,
                conversation_id,
                run_id: request.run_id.as_deref(),
            },
            "bash",
            json!({
                "command": request.command,
                "cwd": cwd.display().to_string(),
            }),
            "Dangerous shell execution requires explicit operator approval.",
        )
        .await
    }
}

struct ApprovalScope<'a> {
    session_id: &'a str,
    conversation_id: &'a str,
    run_id: Option<&'a str>,
}

async fn gated_approval(
    gate: &ApprovalGate,
    runtime: &AgentRuntime,
    scope: ApprovalScope<'_>,
    tool: &str,
    args: serde_json::Value,
    reason: &str,
) -> Result<()> {
    if let Some(run_id) = scope.run_id {
        let _ = runtime
            .mark_awaiting_approval(
                run_id,
                tool,
                RunPolicySnapshot {
                    decision: "ask".to_owned(),
                    approval_state: "pending".to_owned(),
                    sandbox_state: "host".to_owned(),
                    effective_scope: "host".to_owned(),
                    reason: Some(reason.to_owned()),
                },
            )
            .await;
    }

    let approval_result = gate
        .request_approval(
            scope.session_id,
            scope.conversation_id,
            scope.run_id,
            tool,
            args,
        )
        .await;

    if let Some(run_id) = scope.run_id {
        let _ = runtime
            .record_approval_resolution(
                run_id,
                approval_result.is_ok(),
                approval_result
                    .as_ref()
                    .err()
                    .map(ToString::to_string)
                    .or_else(|| Some(format!("Operator approved {tool}."))),
            )
            .await;
    }

    approval_result
}

/// The agent's tool input plus the directory it runs in.
fn approval_args(input: &serde_json::Value, cwd: &Path) -> serde_json::Value {
    let mut args = match input {
        serde_json::Value::Object(map) => map.clone(),
        other => serde_json::Map::from_iter([("input".to_owned(), other.clone())]),
    };
    args.insert("cwd".to_owned(), json!(cwd.display().to_string()));
    serde_json::Value::Object(args)
}

/// Routes a coding agent's permission prompts to the operator's chat session.
struct GatePermission {
    gate: Arc<ApprovalGate>,
    runtime: Arc<AgentRuntime>,
    agent: String,
    cwd: PathBuf,
    session_id: Option<String>,
    conversation_id: Option<String>,
    run_id: Option<String>,
}

#[async_trait]
impl PermissionHandler for GatePermission {
    async fn decide(
        &self,
        tool: &str,
        input: &serde_json::Value,
    ) -> std::result::Result<(), String> {
        let (Some(session_id), Some(conversation_id)) =
            (self.session_id.as_deref(), self.conversation_id.as_deref())
        else {
            return Err("No operator session is available to approve this tool call.".to_owned());
        };
        gated_approval(
            &self.gate,
            &self.runtime,
            ApprovalScope {
                session_id,
                conversation_id,
                run_id: self.run_id.as_deref(),
            },
            &format!("{}:{tool}", self.agent),
            approval_args(input, &self.cwd),
            "Coding agent tool call requires explicit operator approval.",
        )
        .await
        .map_err(|err| err.to_string())
    }
}

#[async_trait]
impl SystemBroker for LocalSystemBroker {
    async fn discard_run_decisions(&self, run_id: &str) -> Result<()> {
        while let Some(request) = self.input_request_gate.find_pending_for_run(run_id).await {
            self.input_request_gate
                .resolve(&request.request_id, InputRequestResult::cancelled())
                .await?;
        }
        while let Some(request) = self.approval_gate.find_pending_for_run(run_id).await {
            self.approval_gate
                .resolve(&request.session_id, &request.request_id, false)
                .await?;
        }
        Ok(())
    }
    async fn inspect_plan(&self, plan_id: &str) -> Result<serde_json::Value> {
        self.work
            .as_ref()
            .ok_or_else(|| AppError::Agent("plan service unavailable".into()))?
            .inspect_scheduled_plan(plan_id)
            .await
    }

    async fn start_scheduled_plan(
        &self,
        plan_id: &str,
        cron_run_id: &str,
        input: Option<&str>,
    ) -> Result<serde_json::Value> {
        self.work
            .as_ref()
            .ok_or_else(|| AppError::Agent("plan service unavailable".into()))?
            .start_scheduled_plan(plan_id, cron_run_id, input)
            .await
    }
    async fn plan(
        &self,
        context: rushdino_agent::PlanToolContext,
        args: serde_json::Value,
    ) -> Result<serde_json::Value> {
        self.work
            .as_ref()
            .ok_or_else(|| AppError::Agent("plan service unavailable".into()))?
            .graph_tool(context, args)
            .await
    }
    async fn command(
        &self,
        context: rushdino_agent::CommandCallContext,
        request: serde_json::Value,
    ) -> Result<serde_json::Value> {
        let commands = self
            .commands
            .as_ref()
            .ok_or_else(|| AppError::Agent("command service unavailable".into()))?;
        let caller = commands.agent_caller(context).await?;
        serde_json::to_value(commands.invoke(&caller, request).await)
            .map_err(|error| AppError::Agent(error.to_string()))
    }
    async fn runs_command_task(&self, run_id: &str) -> Result<bool> {
        match &self.commands {
            Some(commands) => commands.tasks().runs_command_task(run_id).await,
            None => Ok(false),
        }
    }
    async fn execute_shell(&self, request: ShellExecRequest) -> Result<ShellExecResult> {
        self.refuse_command_task(request.run_id.as_deref(), "bash")
            .await?;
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

    async fn run_coding_agent(&self, task: CodingAgentTask) -> Result<CodingAgentOutcome> {
        self.refuse_command_task(task.run_id.as_deref(), "coding_agent")
            .await?;
        let permissions = Arc::new(GatePermission {
            gate: self.approval_gate.clone(),
            runtime: self.runtime.clone(),
            agent: task.agent.clone(),
            cwd: task.cwd.clone(),
            session_id: task.session_id.clone(),
            conversation_id: task.conversation_id.clone(),
            run_id: task.run_id.clone(),
        });
        let run = coding_agents::run(&self.coding_agents, &task, permissions);
        self.safety.kill_switch.guard(run).await
    }

    async fn codex_image_available(&self) -> Result<bool> {
        match &self.codex_images {
            Some(service) => service.available().await,
            None => Ok(false),
        }
    }

    async fn generate_codex_image(
        &self,
        request: rushdino_agent::system_broker::ImageGenerationRequest,
    ) -> Result<Vec<u8>> {
        self.refuse_command_task(request.run_id.as_deref(), "image")
            .await?;
        let service = self.codex_images.as_ref().ok_or_else(|| {
            AppError::ProviderFailed(rushdino_common::provider_failure::ProviderFailure {
                kind: rushdino_common::provider_failure::ProviderErrorKind::Unavailable,
                http_status: None,
                message: "Codex image service is unavailable".into(),
            })
        })?;
        self.safety
            .kill_switch
            .guard(service.generate(&self.coding_agents, request))
            .await
    }

    async fn generate_antigravity_image(
        &self,
        request: rushdino_agent::system_broker::ImageGenerationRequest,
    ) -> Result<Vec<u8>> {
        self.refuse_command_task(request.run_id.as_deref(), "image")
            .await?;
        self.safety
            .kill_switch
            .guard(async {
                let _active = self.antigravity_active.lock().await;
                let binary = self.coding_agents.locate_antigravity().ok_or_else(|| {
                    crate::antigravity_images::unavailable("requires installed Antigravity CLI (agy); install it and sign in with Google")
                })?;
                let auth = self
                    .coding_agents
                    .home
                    .join(".gemini/antigravity-cli/antigravity-oauth-token");
                crate::antigravity_images::generate(&binary, &auth, &request).await
            })
            .await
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
        rushdino_common::db::run_migrations(&pool)
            .await
            .expect("migrations should run");
        let safety = Arc::new(
            rushdino_agent::safety::Safety::load((*pool).clone(), 3)
                .await
                .expect("safety should load"),
        );
        let runtime = Arc::new(AgentRuntime::new(pool));
        let vault = crate::secret_vault::SecretVault::new();
        let broker = LocalSystemBroker::new(gate.clone(), input_gate, runtime, vault, safety);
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
}
