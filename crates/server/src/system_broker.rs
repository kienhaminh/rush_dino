use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;

use rushdino_agent::{
    seatbelt, AgentRuntime, CodingAgentOutcome, CodingAgentTask, InputRequest, InputRequestResult,
    ShellExecRequest, ShellExecResult, SystemBroker,
};
use rushdino_common::{AppError, Result};

use crate::coding_agents::{self, CodingAgentProbe};
use crate::input_request_gate::InputRequestGate;

pub struct LocalSystemBroker {
    input_request_gate: Arc<InputRequestGate>,
    runtime: Arc<AgentRuntime>,
    work: Option<Arc<crate::orchestration::OrchestrationService>>,
    commands: Option<Arc<crate::commands::CommandService>>,
    safety: Arc<rushdino_agent::safety::Safety>,
    coding_agents: CodingAgentProbe,
    coding_agent_home: PathBuf,
    antigravity_active: tokio::sync::Mutex<()>,
    codex_images: Option<Arc<crate::codex_image_service::CodexImageService>>,
}

impl LocalSystemBroker {
    pub fn new(
        input_request_gate: Arc<InputRequestGate>,
        runtime: Arc<AgentRuntime>,
        safety: Arc<rushdino_agent::safety::Safety>,
    ) -> Self {
        Self {
            input_request_gate,
            runtime,
            work: None,
            commands: None,
            safety,
            coding_agents: CodingAgentProbe::from_config(&Default::default()),
            coding_agent_home: rushdino_common::init::canonical_home_dir(),
            codex_images: None,
            antigravity_active: tokio::sync::Mutex::new(()),
        }
    }

    pub(crate) fn with_coding_agents(mut self, probe: CodingAgentProbe, home: PathBuf) -> Self {
        self.coding_agents = probe;
        self.coding_agent_home = home;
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

    pub(crate) fn with_workflow(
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
}

#[async_trait]
impl SystemBroker for LocalSystemBroker {
    async fn discard_run_decisions(&self, run_id: &str) -> Result<()> {
        while let Some(request) = self.input_request_gate.find_pending_for_run(run_id).await {
            self.input_request_gate
                .resolve(&request.request_id, InputRequestResult::cancelled())
                .await?;
        }
        Ok(())
    }
    async fn withdraw_user_input(&self, request_id: &str) -> Result<()> {
        if self.input_request_gate.has_pending(request_id).await {
            let _ = self
                .input_request_gate
                .resolve(request_id, InputRequestResult::cancelled())
                .await;
        }
        Ok(())
    }
    async fn inspect_workflow(&self, workflow_id: &str) -> Result<serde_json::Value> {
        self.work
            .as_ref()
            .ok_or_else(|| AppError::Agent("workflow service unavailable".into()))?
            .inspect_scheduled_workflow(workflow_id)
            .await
    }

    async fn start_scheduled_workflow(
        &self,
        workflow_id: &str,
        cron_run_id: &str,
        input: Option<&str>,
    ) -> Result<serde_json::Value> {
        self.work
            .as_ref()
            .ok_or_else(|| AppError::Agent("workflow service unavailable".into()))?
            .start_scheduled_workflow(workflow_id, cron_run_id, input)
            .await
    }
    async fn workflow(
        &self,
        context: rushdino_agent::WorkflowToolContext,
        args: serde_json::Value,
    ) -> Result<serde_json::Value> {
        self.work
            .as_ref()
            .ok_or_else(|| AppError::Agent("workflow service unavailable".into()))?
            .graph_tool(context, args)
            .await
    }
    async fn task(
        &self,
        context: rushdino_agent::WorkflowToolContext,
        args: serde_json::Value,
    ) -> Result<serde_json::Value> {
        self.work
            .as_ref()
            .ok_or_else(|| AppError::Agent("task service unavailable".into()))?
            .task_tool(context, args)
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
        let workspace = request.workspace.canonicalize().map_err(|err| {
            AppError::Validation(format!(
                "invalid shell_exec workspace '{}': {err}",
                request.workspace.display()
            ))
        })?;
        let cwd = resolve_cwd(request.host_cwd.as_deref(), &workspace)?;
        let timeout = std::time::Duration::from_secs(request.timeout_secs);
        let caller = request.caller.as_ref().map(|caller| caller.encode());
        let env: Vec<(&str, &std::ffi::OsStr)> = caller
            .iter()
            .map(|caller| {
                (
                    rushdino_agent::caller::CALLER_ENV,
                    std::ffi::OsStr::new(caller),
                )
            })
            .collect();

        if seatbelt::available() {
            let folders: Vec<PathBuf> = request
                .writable
                .iter()
                .filter_map(|folder| {
                    crate::coding_agents::writable_folder(folder, &self.coding_agents.home)
                })
                .collect();
            let fence = seatbelt::Fence::for_workspace(&workspace, &request.runtime_home, &folders);
            let output =
                seatbelt::run_fenced(&request.command, &cwd, &fence, &env, timeout).await?;
            if output.status == "timed out" {
                return Err(AppError::Agent("shell_exec timed out".to_owned()));
            }
            let mut stderr = output.stderr;
            if output.status != "exit status: 0" && refused_by_sandbox(&stderr) {
                stderr.push_str(&format!(
                    "\nnote: bash runs in a sandbox that lets it write only in {}, the temp \
                     directories and package caches, and keeps the runtime's credentials and \
                     database closed. A refused write fails with \"Operation not permitted\". \
                     Tools that start their own sandbox, such as SwiftPM, need --disable-sandbox.",
                    workspace.display()
                ));
            }
            return Ok(ShellExecResult {
                exit_status: output.status,
                stdout: output.stdout,
                stderr,
                cwd,
                source_tag: rushdino_security::guardrail::types::SourceTag::LocalFile,
            });
        }

        let output = seatbelt::run_unconfined(&request.command, &cwd, &env, timeout).await?;
        if output.status == "timed out" {
            return Err(AppError::Agent("shell_exec timed out".to_owned()));
        }

        Ok(ShellExecResult {
            exit_status: output.status,
            stdout: output.stdout,
            stderr: output.stderr,
            cwd,
            source_tag: rushdino_security::guardrail::types::SourceTag::LocalFile,
        })
    }

    async fn run_coding_agent(&self, task: CodingAgentTask) -> Result<CodingAgentOutcome> {
        self.refuse_command_task(task.run_id.as_deref(), "coding_agent")
            .await?;
        let run = coding_agents::run(&self.coding_agents, &task, &self.coding_agent_home);
        self.safety.kill_switch.guard(run).await
    }

    async fn run_workflow_coding_agent(
        &self,
        task: CodingAgentTask,
        workflow_id: String,
        attempt_id: String,
    ) -> Result<CodingAgentOutcome> {
        let commands = self
            .commands
            .as_ref()
            .ok_or_else(|| AppError::Validation("Command runtime unavailable.".into()))?;
        let run_id = task
            .run_id
            .as_deref()
            .ok_or_else(|| AppError::Validation("Workflow command binding is required.".into()))?;
        if !commands
            .workflow_coding_binding(run_id, &workflow_id, &attempt_id)
            .await?
        {
            return Err(AppError::Validation(
                "Coding-agent request has no active Workflow binding.".into(),
            ));
        }
        let run = coding_agents::run(&self.coding_agents, &task, &self.coding_agent_home);
        self.safety.kill_switch.guard(run).await
    }

    async fn workflow_coding_agents(&self) -> Vec<String> {
        coding_agents::runnable(&self.coding_agents).await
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

    async fn request_user_input(&self, request: InputRequest) -> Result<InputRequestResult> {
        ask(&self.input_request_gate, &self.runtime, request).await
    }
}

/// Puts a question to the user and waits for the answer; the run shows as awaiting input.
async fn ask(
    gate: &InputRequestGate,
    runtime: &AgentRuntime,
    request: InputRequest,
) -> Result<InputRequestResult> {
    if let Some(run_id) = request.run_id.as_deref() {
        let _ = runtime
            .mark_awaiting_input(run_id, "request_user_input")
            .await;
    }

    let result = gate
        .request_input_as(
            request.request_id,
            &request.session_id,
            &request.conversation_id,
            request.run_id.as_deref(),
            request.payload,
        )
        .await?;

    if let Some(run_id) = request.run_id.as_deref() {
        let _ = runtime
            .record_input_resolution(run_id, result.status.clone())
            .await;
    }

    Ok(result)
}

fn resolve_cwd(requested: Option<&Path>, workspace: &Path) -> Result<PathBuf> {
    let candidate = match requested {
        Some(path) if path.is_absolute() => path.to_path_buf(),
        Some(path) => workspace.join(path),
        None => workspace.to_path_buf(),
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

fn refused_by_sandbox(stderr: &str) -> bool {
    [
        "Operation not permitted",
        "Read-only file system",
        "sandbox_apply",
    ]
    .iter()
    .any(|marker| stderr.contains(marker))
}
