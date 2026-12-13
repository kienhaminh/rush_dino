use std::path::{Path, PathBuf};

use async_trait::async_trait;
use rushdino_agent::{
    sandbox::Blocked, shell_runner, ShellExecRequest, ShellExecResult, ShellExecutor, ShellLaunch,
};
use rushdino_common::{AppError, Result};
use rushdino_security::fence::Fence;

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
        let fence = match &request.caller {
            _ if request.workspace_fenced => Fence {
                writable: shell_runner::space_write_roots(&workspace),
                proxied_network: !env.is_empty(),
            },
            Some(caller) => {
                let granted = rushdino_common::sandbox_grants::values(
                    &self.runtime.database_pool(),
                    &caller.actor,
                    rushdino_common::sandbox_grants::GrantKind::Path,
                )
                .await?;
                let granted: Vec<PathBuf> = granted.into_iter().map(PathBuf::from).collect();
                let user_home = std::env::var_os("HOME").map(PathBuf::from);
                let user_home = user_home.and_then(|home| home.canonicalize().ok());
                rushdino_agent::sandbox::fence_for(
                    &workspace,
                    &granted,
                    user_home.as_deref(),
                    !env.is_empty(),
                )
            }
            // The operator's own commands run without the guard.
            None => Fence::open(),
        };
        // The bot's first command in a repository during this run snapshots it first, so the
        // operator can undo the run's changes.
        if let (Some(caller), Some(run)) = (&request.caller, request.run_id.as_deref()) {
            rushdino_agent::checkpoint::before_change(
                &self.runtime.database_pool(),
                run,
                &caller.actor,
                &cwd,
                request.workspace_fenced.then_some(workspace.as_path()),
            )
            .await;
            if request.workspace_fenced {
                rushdino_agent::mission_folders::ensure_live(caller.mission_id.as_deref())?;
            }
        }
        Ok(ShellLaunch {
            workspace,
            cwd,
            env,
            fence,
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
        let guard = request.os_guard.then(|| shell_runner::ShellGuard {
            home: request.runtime_home.clone(),
            fence: launch.fence.clone(),
        });
        let started = std::time::Instant::now();
        let running = shell_runner::run_shell_with_env(
            &request.command,
            &cwd,
            timeout,
            guard.as_ref(),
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
        let mut blocked = Blocked::default();
        if let Some(guard) = &guard {
            let failed = output.status != "exit status: 0";
            if failed {
                let text = format!("{}\n{}", output.stdout, output.stderr);
                blocked.paths = rushdino_agent::sandbox::blocked_paths(&text, &cwd, &guard.fence);
            }
            if let (Some(egress), Some(caller)) = (&self.egress, &request.caller) {
                blocked.hosts = egress.blocked_since(&caller.actor, started).await;
            }
        }
        Ok(ShellExecResult {
            exit_status: output.status,
            stdout: output.stdout,
            stderr: output.stderr,
            cwd,
            source_tag: rushdino_security::guardrail::types::SourceTag::LocalFile,
            blocked,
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
