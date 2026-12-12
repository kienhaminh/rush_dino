use std::path::{Path, PathBuf};

use async_trait::async_trait;
use rushdino_agent::{shell_runner, ShellExecRequest, ShellExecResult, ShellExecutor, ShellLaunch};
use rushdino_common::{AppError, Result};

use super::LocalSystemBroker;

#[async_trait]
impl ShellExecutor for LocalSystemBroker {
    async fn prepare_shell(&self, request: &ShellExecRequest) -> Result<ShellLaunch> {
        let workspace = request.workspace.canonicalize().map_err(|err| {
            AppError::Validation(format!(
                "invalid shell_exec workspace '{}': {err}",
                request.workspace.display()
            ))
        })?;
        // A removed Space file's turn may still be running; its next command stops here.
        if request.workspace_fenced {
            rushdino_agent::mission_folders::ensure_live(
                request
                    .caller
                    .as_ref()
                    .and_then(|caller| caller.mission_id.as_deref()),
            )?;
        }
        // A pinned Space folder is stored canonical; one that now resolves elsewhere was swapped
        // for a link by a command, and the fence must not follow it.
        if request.workspace_fenced && workspace != request.workspace {
            return Err(AppError::Validation(format!(
                "this mission's Space folder `{}` now leads to `{}`; its work stops here",
                request.workspace.display(),
                workspace.display()
            )));
        }
        let cwd = resolve_cwd(
            request.host_cwd.as_deref(),
            &workspace,
            request.workspace_fenced,
        )?;
        // A bot's command goes through its egress proxy port; the operator's goes direct.
        let env = match (&self.egress, &request.caller) {
            (Some(egress), Some(caller)) => egress.env_for(&caller.actor).await,
            _ => Vec::new(),
        };
        Ok(ShellLaunch {
            workspace,
            cwd,
            env,
        })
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
        let timeout = std::time::Duration::from_secs(request.timeout_secs);
        let cwd = launch.cwd.clone();
        let guard_home = request.os_guard.then_some(request.runtime_home.as_path());
        let running = shell_runner::run_shell_with_env(
            &request.command,
            &cwd,
            timeout,
            guard_home,
            &launch.env,
            request.caller.is_some(),
            request
                .workspace_fenced
                .then_some(launch.workspace.as_path()),
        );
        // A removed Space file's command stops with it, mid-run.
        let mission = request
            .workspace_fenced
            .then(|| request.caller.as_ref()?.mission_id.as_deref())
            .flatten();
        let output = rushdino_agent::mission_folders::until_retired(mission, running).await?;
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
}

fn resolve_cwd(
    requested: Option<&Path>,
    workspace: &Path,
    workspace_fenced: bool,
) -> Result<PathBuf> {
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

    if workspace_fenced && !canonical.starts_with(workspace) {
        return Err(AppError::Validation(format!(
            "shell_exec cwd '{}' escapes fenced workspace '{}'",
            canonical.display(),
            workspace.display()
        )));
    }

    Ok(canonical)
}
