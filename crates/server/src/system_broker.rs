use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use tokio::process::Command;

use rushdino_agent::{
    system_broker::{
        InputFieldOption, InputFieldSpec, InputFieldType, InputRequestKind, InputRequestPayload,
        InputRequestSpec,
    },
    AgentRuntime, CodingAgentOutcome, CodingAgentTask, InputRequest, InputRequestResult,
    InputRequestStatus, ShellExecRequest, ShellExecResult, SystemBroker,
};
use rushdino_common::{AppError, Result};

use crate::coding_agents::{self, CodingAgentProbe, PermissionHandler};
use crate::input_request_gate::InputRequestGate;

pub struct LocalSystemBroker {
    input_request_gate: Arc<InputRequestGate>,
    runtime: Arc<AgentRuntime>,
    work: Option<Arc<crate::orchestration::OrchestrationService>>,
    commands: Option<Arc<crate::commands::CommandService>>,
    safety: Arc<rushdino_agent::safety::Safety>,
    coding_agents: CodingAgentProbe,
    config_path: Option<PathBuf>,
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
            config_path: None,
            codex_images: None,
            antigravity_active: tokio::sync::Mutex::new(()),
        }
    }

    pub(crate) fn with_coding_agents(
        mut self,
        probe: CodingAgentProbe,
        config_path: PathBuf,
    ) -> Self {
        self.coding_agents = probe;
        self.config_path = Some(config_path);
        self
    }

    /// Whether a coding agent asks before its tool calls; read per run so the setting applies
    /// without a restart.
    fn coding_agent_asks(&self) -> bool {
        self.config_path
            .as_deref()
            .and_then(|path| rushdino_common::AppConfig::load_from_path(path).ok())
            .is_some_and(|config| {
                config.coding_agents.permission_mode
                    == rushdino_common::config::CodingAgentPermissions::Ask
            })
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
        let mut cmd = Command::new("sh");
        cmd.args(["-c", &request.command]).current_dir(&cwd);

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
        let permissions = self.coding_agent_asks().then(|| {
            Arc::new(ChatPermission {
                input_gate: self.input_request_gate.clone(),
                runtime: self.runtime.clone(),
                agent: task.agent.clone(),
                cwd: task.cwd.clone(),
                session_id: task.session_id.clone(),
                conversation_id: task.conversation_id.clone(),
                run_id: task.run_id.clone(),
            }) as Arc<dyn PermissionHandler>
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
        .request_input(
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

/// Asks in the chat before a coding agent uses a tool it is not already allowed to use.
struct ChatPermission {
    input_gate: Arc<InputRequestGate>,
    runtime: Arc<AgentRuntime>,
    agent: String,
    cwd: PathBuf,
    session_id: Option<String>,
    conversation_id: Option<String>,
    run_id: Option<String>,
}

#[async_trait]
impl PermissionHandler for ChatPermission {
    async fn decide(
        &self,
        tool: &str,
        input: &serde_json::Value,
    ) -> std::result::Result<(), String> {
        let (Some(session_id), Some(conversation_id)) =
            (self.session_id.clone(), self.conversation_id.clone())
        else {
            return Err("No conversation is available to ask about this tool call.".to_owned());
        };
        let detail = ["command", "file_path", "pattern", "path"]
            .iter()
            .find_map(|key| input[*key].as_str())
            .unwrap_or_default();
        let option = |label: &str, value: &str| InputFieldOption {
            label: label.to_owned(),
            value: value.to_owned(),
        };
        let request = InputRequest {
            request_id: uuid::Uuid::new_v4().to_string(),
            session_id,
            conversation_id,
            run_id: self.run_id.clone(),
            payload: InputRequestPayload {
                spec: InputRequestSpec {
                    kind: InputRequestKind::Question,
                    title: format!("{} wants to use {tool}", self.agent),
                    description: Some(format!("{detail}\nin {}", self.cwd.display())),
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
            created_at: chrono::Utc::now().to_rfc3339(),
        };
        let result = ask(&self.input_gate, &self.runtime, request)
            .await
            .map_err(|error| error.to_string())?;
        match (result.status, result.values) {
            (InputRequestStatus::Submitted, Some(values)) => match values["decision"].as_str() {
                Some("allow") => Ok(()),
                Some("deny") | None => Err("The operator denied this tool call.".to_owned()),
                Some(instead) => Err(format!("The operator answered: {instead}")),
            },
            _ => Err("The operator skipped this tool call.".to_owned()),
        }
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
