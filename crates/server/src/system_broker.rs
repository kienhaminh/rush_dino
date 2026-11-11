use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;

use rushdino_agent::{
    seatbelt, AgentRuntime, InputRequest, InputRequestResult, ShellExecRequest, ShellExecResult,
    ShellLaunch, SystemBroker,
};
use rushdino_common::{AppError, Result};

use crate::input_request_gate::InputRequestGate;
use crate::local_cli::LocalCliProbe;

pub struct LocalSystemBroker {
    input_request_gate: Arc<InputRequestGate>,
    runtime: Arc<AgentRuntime>,
    api_host: String,
    api_port: u16,
    work: Option<Arc<crate::orchestration::OrchestrationService>>,
    commands: Option<Arc<crate::commands::CommandService>>,
    safety: Arc<rushdino_agent::safety::Safety>,
    local_clis: LocalCliProbe,
    antigravity_active: tokio::sync::Mutex<()>,
    codex_images: Option<Arc<crate::codex_image_service::CodexImageService>>,
    user_message_paths: Option<(PathBuf, PathBuf)>,
}

impl LocalSystemBroker {
    pub fn new(
        input_request_gate: Arc<InputRequestGate>,
        runtime: Arc<AgentRuntime>,
        safety: Arc<rushdino_agent::safety::Safety>,
        api_host: String,
        api_port: u16,
    ) -> Self {
        Self {
            input_request_gate,
            runtime,
            api_host,
            api_port,
            work: None,
            commands: None,
            safety,
            local_clis: LocalCliProbe::from_config(&Default::default()),
            codex_images: None,
            user_message_paths: None,
            antigravity_active: tokio::sync::Mutex::new(()),
        }
    }

    pub(crate) fn with_local_clis(mut self, probe: LocalCliProbe) -> Self {
        self.local_clis = probe;
        self
    }

    pub(crate) fn with_user_messages(mut self, config: PathBuf, credentials: PathBuf) -> Self {
        self.user_message_paths = Some((config, credentials));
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

    /// Runs bound to a command task have no unrestricted shell or image
    /// backend; processes go through the confined `exec.process`.
    async fn refuse_command_task(&self, run_id: Option<&str>, tool: &str) -> Result<()> {
        let (Some(commands), Some(run_id)) = (&self.commands, run_id) else {
            return Ok(());
        };
        if commands.run_is_command_task(run_id).await? {
            return Err(AppError::Agent(format!(
                "{tool} is unavailable in a command task. Launch processes with exec.process: \
                 confined to the task's workspace, with a durable execution handle."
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

    async fn validate_scheduled_task(&self, target: &serde_json::Value) -> Result<()> {
        self.work
            .as_ref()
            .ok_or_else(|| AppError::Agent("workflow service unavailable".into()))?
            .validate_scheduled_task(target)
            .await
    }

    async fn start_scheduled_task(
        &self,
        target: &serde_json::Value,
        cron_run_id: &str,
    ) -> Result<serde_json::Value> {
        self.work
            .as_ref()
            .ok_or_else(|| AppError::Agent("workflow service unavailable".into()))?
            .start_scheduled_task(target, cron_run_id)
            .await
    }

    async fn inspect_scheduled_task(&self, task_id: &str) -> Result<serde_json::Value> {
        self.work
            .as_ref()
            .ok_or_else(|| AppError::Agent("workflow service unavailable".into()))?
            .inspect_scheduled_task(task_id)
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
    async fn runs_command_task(&self, run_id: &str) -> Result<bool> {
        match &self.commands {
            Some(commands) => commands.tasks().runs_command_task(run_id).await,
            None => Ok(false),
        }
    }
    async fn execute_cli(&self, request: &ShellExecRequest) -> Result<Option<ShellExecResult>> {
        let Some(commands) = &self.commands else {
            return Ok(None);
        };
        let caller = request.caller.as_ref();
        let mut command_task = false;
        for run in [
            request.run_id.as_deref(),
            caller.and_then(|c| c.root_run.as_deref()),
        ]
        .into_iter()
        .flatten()
        {
            command_task |= commands.run_is_command_task(run).await?;
        }
        if !command_task {
            let Some(words) = rushdino_common::commands::split_cli_words(&request.command) else {
                return Ok(None);
            };
            if !matches!(words.as_slice(), [program, group, action, ..]
                if program == "rushdino" && group == "run" && action == "wait")
            {
                return Ok(None);
            }
            let args = rushdino_common::commands::RunWaitArgs::parse(&words[3..])
                .map_err(|error| AppError::Validation(error.message))?;
            let caller = caller
                .ok_or_else(|| AppError::Validation("run wait requires its caller".into()))?;
            if caller.run != request.run_id || request.host_cwd.is_some() {
                return Err(AppError::Validation(
                    "run wait cannot change caller or host directory".into(),
                ));
            }
            self.runtime.ensure_sees_run(&args.id, Some(caller)).await?;
            if caller.run.as_deref() == Some(args.id.as_str()) {
                return Err(AppError::Validation("a run cannot wait for itself".into()));
            }
            let snapshot = tokio::time::timeout(
                std::time::Duration::from_secs(request.timeout_secs),
                self.runtime.wait_for_run(
                    &args.id,
                    std::time::Duration::from_millis(args.timeout_ms),
                    args.finished,
                ),
            )
            .await
            .map_err(|_| AppError::Agent("shell_exec timed out".into()))??;
            let stdout = if args.json {
                serde_json::to_string_pretty(&snapshot)
                    .map_err(|error| AppError::Agent(error.to_string()))?
            } else {
                format!(
                    "  {} {} {}\n      {} / {}\n",
                    snapshot.state.as_str(),
                    snapshot.title,
                    snapshot.id,
                    snapshot.provider,
                    snapshot.model
                )
            };
            return Ok(Some(ShellExecResult {
                exit_status: "exit status: 0".into(),
                stdout,
                stderr: String::new(),
                cwd: request.workspace.clone(),
                source_tag: rushdino_security::guardrail::types::SourceTag::LocalFile,
            }));
        }
        let caller = caller
            .ok_or_else(|| AppError::Validation("command-task CLI requires its caller".into()))?;
        if caller.run != request.run_id || request.host_cwd.is_some() {
            return Err(AppError::Validation(
                "command-task CLI cannot change caller or host directory".into(),
            ));
        }
        let result = commands.invoke_task_cli(caller, &request.command).await?;
        Ok(Some(ShellExecResult {
            exit_status: result.exit_code().to_string(),
            stdout: serde_json::to_string(&result)
                .map_err(|error| AppError::Agent(error.to_string()))?,
            stderr: String::new(),
            cwd: request.workspace.clone(),
            source_tag: rushdino_security::guardrail::types::SourceTag::LocalFile,
        }))
    }

    async fn prepare_shell(&self, request: &ShellExecRequest) -> Result<ShellLaunch> {
        self.refuse_command_task(request.run_id.as_deref(), "bash")
            .await?;
        let workspace = request.workspace.canonicalize().map_err(|err| {
            AppError::Validation(format!(
                "invalid shell_exec workspace '{}': {err}",
                request.workspace.display()
            ))
        })?;
        let cwd = resolve_cwd(request.host_cwd.as_deref(), &workspace)?;
        let full_access =
            request.permission_policy == rushdino_agent::caller::PermissionPolicy::FullAccess;
        if request.workspace_only && seatbelt::shell_fence().is_none() {
            return Err(AppError::Agent(
                "delegated workspace requires an available shell fence".into(),
            ));
        }
        let fence = (request.workspace_only || !full_access && seatbelt::shell_fence().is_some())
            .then(|| {
                let folders: Vec<PathBuf> = request
                    .writable
                    .iter()
                    .filter_map(|folder| {
                        crate::writable_folders::writable_folder(folder, &self.local_clis.home)
                    })
                    .collect();
                let mut fence =
                    seatbelt::Fence::for_workspace(&workspace, &request.runtime_home, &folders);
                if request.workspace_only {
                    fence.writable = vec![workspace.clone()];
                }
                fence
            });
        Ok(ShellLaunch {
            workspace,
            cwd,
            fence,
            env: Vec::new(),
            caller_token: None,
        })
    }

    async fn activate_shell(
        &self,
        request: &ShellExecRequest,
        mut launch: ShellLaunch,
    ) -> Result<ShellLaunch> {
        if launch.caller_token.is_some() || !launch.env.is_empty() {
            return Err(AppError::Validation(
                "shell launch already activated".into(),
            ));
        }
        launch.caller_token = request.caller.clone().map(|caller| {
            self.runtime.caller_tokens().issue(
                caller,
                std::time::Duration::from_secs(
                    if rushdino_agent::approval_checkpoint::current().is_some() {
                        365 * 24 * 3600
                    } else {
                        request.timeout_secs
                    },
                ),
            )
        });
        if let Some(token) = &launch.caller_token {
            launch.env.push((
                rushdino_agent::caller_tokens::CALLER_TOKEN_ENV.to_owned(),
                token.secret().to_owned(),
            ));
            launch
                .env
                .push(("RUSHDINO_HOST".to_owned(), self.api_host.clone()));
            launch
                .env
                .push(("RUSHDINO_PORT".to_owned(), self.api_port.to_string()));
        }
        Ok(launch)
    }

    async fn execute_shell(&self, request: ShellExecRequest) -> Result<ShellExecResult> {
        let launch = self.prepare_shell(&request).await?;
        self.execute_prepared_shell(request, launch).await
    }

    async fn execute_prepared_shell(
        &self,
        request: ShellExecRequest,
        launch: ShellLaunch,
    ) -> Result<ShellExecResult> {
        let launch = self.activate_shell(&request, launch).await?;
        if rushdino_agent::approval_checkpoint::current().is_some()
            && std::env::current_exe()?.file_stem().is_some_and(|name| {
                let server = name == "rushdino-server";
                #[cfg(feature = "test-support")]
                let server = server || name == "rushdino-server-it";
                server
            })
        {
            // Integration-test hold for the claim-to-durable-launch crash window.
            #[cfg(feature = "test-support")]
            if let Ok(path) = std::env::var("RUSHDINO_IT_HOLD_DURABLE_LAUNCH") {
                std::fs::write(path, b"held")?;
                std::future::pending::<()>().await;
            }
            let pool = self.runtime.database_pool();
            let id = rushdino_agent::durable_shell::DurableShellStore::start(
                pool.clone(),
                &request,
                &launch,
            )
            .await?;
            return rushdino_agent::durable_shell::DurableShellStore::wait(pool, &id).await;
        }
        let timeout = std::time::Duration::from_secs(request.timeout_secs);
        let env: Vec<(&str, &std::ffi::OsStr)> = launch
            .env
            .iter()
            .map(|(key, value)| (key.as_str(), std::ffi::OsStr::new(value)))
            .collect();
        let cwd = launch.cwd.clone();
        let output = seatbelt::run_shell(
            &request.command,
            &cwd,
            &request.runtime_home,
            launch.fence.as_ref(),
            &env,
            timeout,
        )
        .await?;
        if output.status == "timed out" {
            return Err(AppError::Agent("shell_exec timed out".to_owned()));
        }
        let mut stderr = redact(&launch, &output.stderr);
        if launch.fence.is_some()
            && output.status != "exit status: 0"
            && refused_by_sandbox(&stderr)
        {
            stderr.push_str(&sandbox_note(&launch.workspace, &request.runtime_home));
        }
        Ok(ShellExecResult {
            exit_status: output.status,
            stdout: redact(&launch, &output.stdout),
            stderr,
            cwd,
            source_tag: rushdino_security::guardrail::types::SourceTag::LocalFile,
        })
    }

    async fn resume_shell(&self, id: &str) -> Result<ShellExecResult> {
        let pool = self.runtime.database_pool();
        let digest =
            sqlx::query_scalar::<_, Vec<u8>>("SELECT token_digest FROM durable_shells WHERE id=?")
                .bind(id)
                .fetch_one(&*pool)
                .await?;
        let _lease = self.runtime.caller_tokens().hold_restored(&digest);
        rushdino_agent::durable_shell::DurableShellStore::wait(pool, id).await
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
        self.refuse_command_task(request.run_id.as_deref(), "rushdino image generate")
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
            .guard(service.generate(&self.local_clis, request))
            .await
    }

    async fn generate_antigravity_image(
        &self,
        request: rushdino_agent::system_broker::ImageGenerationRequest,
    ) -> Result<Vec<u8>> {
        self.refuse_command_task(request.run_id.as_deref(), "rushdino image generate")
            .await?;
        self.safety
            .kill_switch
            .guard(async {
                let _active = self.antigravity_active.lock().await;
                let binary = self.local_clis.locate_antigravity().ok_or_else(|| {
                    crate::antigravity_images::unavailable("requires installed Antigravity CLI (agy); install it and sign in with Google")
                })?;
                let auth = self
                    .local_clis
                    .home
                    .join(".gemini/antigravity-cli/antigravity-oauth-token");
                crate::antigravity_images::generate(&binary, &auth, &request).await
            })
            .await
    }

    async fn send_user_message(
        &self,
        request: rushdino_agent::system_broker::UserMessageRequest,
    ) -> Result<String> {
        let (config, credentials) = self
            .user_message_paths
            .as_ref()
            .ok_or_else(|| AppError::Agent("User messaging is unavailable.".into()))?;
        crate::telegram::notifications::publish_progress(
            self.runtime.database_pool().as_ref(),
            config,
            credentials,
            request,
        )
        .await
    }

    async fn request_user_input(&self, request: InputRequest) -> Result<InputRequestResult> {
        ask(&self.input_request_gate, &self.runtime, request, false).await
    }

    async fn request_shell_approval(&self, request: InputRequest) -> Result<InputRequestResult> {
        ask(&self.input_request_gate, &self.runtime, request, true).await
    }
}

/// Puts a question to the user and waits for the answer; the run shows as awaiting input.
async fn ask(
    gate: &InputRequestGate,
    runtime: &AgentRuntime,
    request: InputRequest,
    approval: bool,
) -> Result<InputRequestResult> {
    if let Some(run_id) = request.run_id.as_deref() {
        let _ = runtime
            .mark_awaiting_input(run_id, "request_user_input")
            .await;
    }

    let result = if approval {
        gate.request_approval_as(
            request.request_id,
            &request.session_id,
            &request.conversation_id,
            request.run_id.as_deref(),
            request.payload,
        )
        .await?
    } else {
        gate.request_input_as(
            request.request_id,
            &request.session_id,
            &request.conversation_id,
            request.run_id.as_deref(),
            request.payload,
        )
        .await?
    };

    if let Some(run_id) = request.run_id.as_deref() {
        let _ = runtime
            .record_input_resolution(run_id, result.status.clone())
            .await;
    }

    Ok(result)
}

/// A command's output with its caller token, and anything shaped like one, hidden (ADR 0061).
fn redact(launch: &ShellLaunch, text: &str) -> String {
    match &launch.caller_token {
        Some(token) => token.redact(text),
        None => rushdino_agent::caller_tokens::redact(text),
    }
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
    let landlock = seatbelt::shell_fence() == Some(seatbelt::FenceKind::Landlock);
    [
        "Operation not permitted",
        "Read-only file system",
        "sandbox_apply",
    ]
    .iter()
    .any(|marker| stderr.contains(marker))
        || (landlock && stderr.contains("Permission denied"))
}

/// What a fenced command that failed on a refused write is told about the fence (ADR 0018).
fn sandbox_note(workspace: &Path, runtime_home: &Path) -> String {
    let mut note = format!(
        "\nnote: bash runs in a sandbox that lets it write only in {}, the temp directories and \
         package caches, and keeps the runtime's credentials and database closed.",
        workspace.display()
    );
    if seatbelt::shell_fence() == Some(seatbelt::FenceKind::Landlock) {
        let home = runtime_home
            .canonicalize()
            .unwrap_or_else(|_| runtime_home.into());
        if workspace == home {
            note.push_str(&format!(
                " New files cannot be created directly in {}, which holds them; create them in \
                 one of its folders or a temp directory.",
                home.display()
            ));
        }
        note.push_str(" A refused write fails with \"Permission denied\".");
    } else {
        note.push_str(
            " A refused write fails with \"Operation not permitted\". Tools that start their \
             own sandbox, such as SwiftPM, need --disable-sandbox.",
        );
    }
    note
}

#[cfg(test)]
#[path = "system_broker_tests.rs"]
mod tests;
