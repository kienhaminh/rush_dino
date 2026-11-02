//! Admitting a background process (ADR 0060): the same refusals, risk check, workspace and fence
//! as the caller's `bash`, then the registry runs it.
use std::{path::PathBuf, sync::Arc, time::Duration};

use rushdino_common::{AppError, Result};
use serde::Deserialize;

use crate::{
    background_processes::{BackgroundProcesses, Launch, ProcessView},
    caller::Caller,
    danger::{Chat, Guard, GuardPolicy},
    library::Library,
    safety::Safety,
    system_broker::{SharedSystemBroker, ShellExecRequest},
    AgentEngine,
};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartProcess {
    pub command: String,
    /// Where it starts: absolute, or relative to the caller's workspace.
    pub cwd: Option<String>,
    pub name: Option<String>,
    pub max_lifetime_secs: Option<u64>,
}

pub(crate) struct ProcessLauncher {
    pub(crate) processes: Arc<BackgroundProcesses>,
    pub(crate) guard: Arc<Guard>,
    pub(crate) library: Arc<Library>,
    pub(crate) broker: SharedSystemBroker,
    pub(crate) home: PathBuf,
    pub(crate) safety: Arc<Safety>,
}

impl ProcessLauncher {
    /// An agent's process starts like its `bash` command would: refused in a command task and
    /// while the kill switch is engaged, judged by the risk check (asking in its chat when
    /// risky), in its workspace and fence. The operator's starts unconfined, in `cwd`.
    pub(crate) async fn start(
        &self,
        caller: Option<&Caller>,
        request: StartProcess,
    ) -> Result<ProcessView> {
        let command = request.command.trim().to_owned();
        if command.is_empty() {
            return Err(AppError::Validation("command is required".into()));
        }
        if crate::tools::bash::references_sensitive_file(&command)
            && !caller.is_some_and(|caller| {
                caller.permission_policy == crate::caller::PermissionPolicy::FullAccess
            })
        {
            return Err(AppError::Validation(
                "Access denied: commands may not reference credential files.".into(),
            ));
        }
        let lifetime = request.max_lifetime_secs.map(Duration::from_secs);
        let Some(caller) = caller else {
            let cwd = PathBuf::from(request.cwd.as_deref().unwrap_or("."));
            let cwd = if cwd.is_absolute() {
                cwd
            } else {
                self.home.join(cwd)
            };
            let cwd = cwd
                .canonicalize()
                .ok()
                .filter(|cwd| cwd.is_dir())
                .ok_or_else(|| {
                    AppError::Validation(format!("{} is not a directory", cwd.display()))
                })?;
            return self
                .safety
                .kill_switch
                .serialize_start(|| {
                    self.processes.start(Launch {
                        command,
                        cwd,
                        fence: None,
                        env: Vec::new(),
                        name: request.name,
                        lifetime,
                        owner: None,
                        caller_token: None,
                    })
                })
                .await;
        };
        if caller.workspace_only && caller.depth > 0 {
            return Err(AppError::Validation(
                "Background processes are unavailable in delegated worktrees; use a foreground command so changes finish before handoff.".into(),
            ));
        }
        if self.safety.kill_switch.engaged() {
            return Err(crate::safety::halted());
        }
        let workspace = caller
            .workspace
            .as_deref()
            .map_or_else(|| self.home.clone(), PathBuf::from);
        let writable = match (&caller.project, caller.workspace_only) {
            (Some(project), false) => self.library.linked_folders(project).await?,
            _ => Vec::new(),
        };
        let shell = ShellExecRequest {
            command: command.clone(),
            workspace: workspace.clone(),
            runtime_home: self.home.clone(),
            writable,
            workspace_only: caller.workspace_only,
            host_cwd: request.cwd.map(PathBuf::from),
            // Bounds the caller token's life; the registry ends the process itself.
            timeout_secs: lifetime
                .unwrap_or(crate::background_processes::DEFAULT_LIFETIME)
                .as_secs(),
            session_id: caller.session.clone(),
            conversation_id: caller.conversation.clone(),
            run_id: caller.run.clone(),
            caller: Some(caller.clone()),
        };
        // Resolve first: a refused command task or a bad directory fails before anyone is asked.
        let launch = self.broker.prepare_shell(&shell).await?;
        let chat = Chat::of(&caller.context());
        let policy = match caller.permission_policy {
            crate::caller::PermissionPolicy::Standard => GuardPolicy::Standard,
            crate::caller::PermissionPolicy::AutoReview => GuardPolicy::AutoReview {
                task: caller.permission_task.as_deref(),
            },
            crate::caller::PermissionPolicy::FullAccess => GuardPolicy::FullAccess,
        };
        self.safety
            .kill_switch
            .guard(self.guard.authorize_launch(
                policy,
                &caller.actor,
                chat.as_ref(),
                &command,
                Some(&launch.workspace),
                Some(&launch.cwd),
                launch.fence.as_ref(),
            ))
            .await?;
        if self.safety.kill_switch.engaged() {
            return Err(crate::safety::halted());
        }
        let launch = self
            .safety
            .kill_switch
            .guard(self.broker.activate_shell(&shell, launch))
            .await?;
        if self.safety.kill_switch.engaged() {
            return Err(crate::safety::halted());
        }
        self.safety
            .kill_switch
            .admit(|| {
                self.processes.start(Launch {
                    command,
                    cwd: launch.cwd,
                    fence: launch.fence,
                    env: launch.env,
                    name: request.name,
                    lifetime,
                    owner: Some(caller.clone()),
                    caller_token: launch.caller_token,
                })
            })
            .await
    }
}

impl AgentEngine {
    /// Starts a background process for `caller`, or for the operator when none.
    pub async fn start_background_process(
        &self,
        caller: Option<&Caller>,
        request: StartProcess,
    ) -> Result<ProcessView> {
        self.process_launcher.start(caller, request).await
    }
}

#[cfg(test)]
#[path = "engine_background_processes_tests.rs"]
mod tests;
