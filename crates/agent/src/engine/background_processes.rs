//! Admitting a background process (ADR 0060): workspace resolution, credential-file check,
//! and process-registry execution.
use std::{path::PathBuf, sync::Arc, time::Duration};

use rushdino_common::{AppError, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    background_processes::{BackgroundProcesses, Launch, ProcessEnded, ProcessView},
    caller::Caller,
    safety::Safety,
    system_broker::{SharedShellExecutor, ShellExecRequest},
    AgentEngine,
};

#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct StartProcess {
    #[serde(default)]
    pub operation_id: Option<String>,
    pub command: String,
    /// Where it starts: absolute, or relative to the caller's workspace.
    pub cwd: Option<String>,
    pub name: Option<String>,
    pub max_lifetime_secs: Option<u64>,
    #[serde(default)]
    pub idle_timeout_secs: Option<u64>,
}

pub(crate) struct ProcessLauncher {
    pub(crate) processes: Arc<BackgroundProcesses>,
    pub(crate) broker: SharedShellExecutor,
    pub(crate) home: PathBuf,
    pub(crate) safety: Arc<Safety>,
    pub(crate) tracer: Option<Arc<crate::tracing::TraceStore>>,
}

impl ProcessLauncher {
    pub(crate) async fn start(
        &self,
        caller: Option<&Caller>,
        request: StartProcess,
    ) -> Result<ProcessView> {
        let command = request.command.trim().to_owned();
        if command.is_empty() {
            return Err(AppError::Validation("command is required".into()));
        }
        if crate::shell_runner::references_sensitive_file(&command) {
            return Err(AppError::forbidden(
                "credential_file_forbidden",
                "commands may not reference credential files",
            ));
        }
        let lifetime = request.max_lifetime_secs.map(Duration::from_secs);
        let idle_timeout = request.idle_timeout_secs.map(Duration::from_secs);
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
                .maintenance
                .admit_async(|| async {
                    self.processes
                        .start_durable(Launch {
                            command,
                            cwd,
                            env: Vec::new(),
                            name: request.name,
                            lifetime,
                            idle_timeout,
                            owner: None,
                            tracer: self.tracer.clone(),
                            guard: None,
                        })
                        .await
                })
                .await;
        };
        let workspace = caller.workspace.as_deref().map_or_else(
            || rushdino_common::init::work_dir(&self.home),
            PathBuf::from,
        );
        let shell = ShellExecRequest {
            command: command.clone(),
            workspace: workspace.clone(),
            runtime_home: self.home.clone(),
            workspace_fenced: caller.workspace_fenced,
            host_cwd: request.cwd.map(PathBuf::from),
            timeout_secs: lifetime
                .unwrap_or(crate::background_processes::DEFAULT_LIFETIME)
                .as_secs(),
            session_id: caller.session.clone(),
            conversation_id: caller.conversation.clone(),
            run_id: caller.run.clone(),
            caller: Some(caller.clone()),
            // Only resolves the working folder; the launch below sets its own guard.
            os_guard: true,
        };
        let launch = self.broker.prepare_shell(&shell).await?;
        self.safety
            .maintenance
            .admit_async(|| async {
                self.processes
                    .start_durable(Launch {
                        command,
                        cwd: launch.cwd,
                        env: launch.env,
                        name: request.name,
                        lifetime,
                        idle_timeout,
                        owner: Some(caller.clone()),
                        tracer: self.tracer.clone(),
                        guard: Some(crate::shell_runner::ShellGuard {
                            home: self.home.clone(),
                            fence: launch.fence,
                        }),
                    })
                    .await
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

impl AgentEngine {
    /// Wakes Dino for a background process of its that ended unseen (`crate::process_wake`).
    pub async fn wake_for_ended_process(
        &self,
        processes: &BackgroundProcesses,
        ended: ProcessEnded,
    ) -> Result<bool> {
        crate::process_wake::deliver(processes, &self.pool, &self.message_store, ended).await
    }
}
