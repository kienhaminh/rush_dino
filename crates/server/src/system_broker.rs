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
    commands: Option<Arc<crate::commands::CommandService>>,
    local_clis: LocalCliProbe,
    antigravity_active: tokio::sync::Mutex<()>,
    codex_images: Option<Arc<crate::codex_image_service::CodexImageService>>,
}

impl LocalSystemBroker {
    pub fn new(
        input_request_gate: Arc<InputRequestGate>,
        runtime: Arc<AgentRuntime>,
        api_host: String,
        api_port: u16,
    ) -> Self {
        Self {
            input_request_gate,
            runtime,
            api_host,
            api_port,
            commands: None,
            local_clis: LocalCliProbe::from_config(&Default::default()),
            codex_images: None,
            antigravity_active: tokio::sync::Mutex::new(()),
        }
    }

    pub(crate) fn with_local_clis(mut self, probe: LocalCliProbe) -> Self {
        self.local_clis = probe;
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

    pub(crate) fn with_commands(mut self, commands: Arc<crate::commands::CommandService>) -> Self {
        self.commands = Some(commands);
        self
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
    async fn execute_cli(&self, request: &ShellExecRequest) -> Result<Option<ShellExecResult>> {
        let Some(commands) = &self.commands else {
            return Ok(None);
        };
        let Some(caller) = request.caller.as_ref() else {
            return Ok(None);
        };
        if caller.run != request.run_id || request.host_cwd.is_some() {
            return Ok(None);
        }
        let Some(result) = commands
            .invoke_management_cli(caller, &request.command, request.timeout_secs)
            .await?
        else {
            return Ok(None);
        };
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
        let workspace = request.workspace.canonicalize().map_err(|err| {
            AppError::Validation(format!(
                "invalid shell_exec workspace '{}': {err}",
                request.workspace.display()
            ))
        })?;
        // A removed Build Session's turn may still be running; its next command stops here.
        if request.workspace_fenced {
            rushdino_agent::mission_folders::ensure_live(
                request
                    .caller
                    .as_ref()
                    .and_then(|caller| caller.mission_id.as_deref()),
            )?;
        }
        // A pinned Build folder is stored canonical; one that now resolves elsewhere was swapped
        // for a link by a command, and the fence must not follow it.
        if request.workspace_fenced && workspace != request.workspace {
            return Err(AppError::Validation(format!(
                "this session's folder `{}` now leads to `{}`; its work stops here",
                request.workspace.display(),
                workspace.display()
            )));
        }
        let cwd = resolve_cwd(request.host_cwd.as_deref(), &workspace)?;
        let full_access =
            request.permission_policy == rushdino_agent::caller::PermissionPolicy::FullAccess;
        // The operator's Sandbox switch, read once for this launch; a delegate's one-folder fence
        // does not follow it.
        let sandbox = self.runtime.sandbox();
        if request.workspace_only && seatbelt::shell_fence().is_none() {
            return Err(AppError::Agent(
                "delegated workspace requires an available shell fence".into(),
            ));
        }
        if sandbox && request.workspace_fenced && seatbelt::shell_fence().is_none() {
            return Err(AppError::Agent(
                "a Build project folder requires an available shell fence".into(),
            ));
        }
        let fence = (request.workspace_only
            || sandbox && request.workspace_fenced
            || sandbox && !full_access && seatbelt::shell_fence().is_some())
        .then(|| {
            let mut fence = seatbelt::Fence::for_workspace(&workspace, &request.runtime_home);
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
                let server = name == "rushdino";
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
        let running = seatbelt::run_shell(
            &request.command,
            &cwd,
            &request.runtime_home,
            launch.fence.as_ref(),
            &env,
            timeout,
        );
        // A removed Build Session's command stops with it, mid-run.
        let mission = request
            .workspace_fenced
            .then(|| request.caller.as_ref()?.mission_id.as_deref())
            .flatten();
        let output = rushdino_agent::mission_folders::until_retired(mission, running).await?;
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
        let service = self.codex_images.as_ref().ok_or_else(|| {
            AppError::ProviderFailed(rushdino_common::provider_failure::ProviderFailure {
                kind: rushdino_common::provider_failure::ProviderErrorKind::Unavailable,
                http_status: None,
                message: "Codex image service is unavailable".into(),
            })
        })?;
        service.generate(&self.local_clis, request).await
    }

    async fn generate_antigravity_image(
        &self,
        request: rushdino_agent::system_broker::ImageGenerationRequest,
    ) -> Result<Vec<u8>> {
        let _active = self.antigravity_active.lock().await;
        let binary = self.local_clis.locate_antigravity().ok_or_else(|| {
            crate::antigravity_images::unavailable(
                "requires installed Antigravity CLI (agy); install it and sign in with Google",
            )
        })?;
        let auth = self
            .local_clis
            .home
            .join(".gemini/antigravity-cli/antigravity-oauth-token");
        crate::antigravity_images::generate(&binary, &auth, &request).await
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
