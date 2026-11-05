//! Admitting a background process (ADR 0060): the same refusals, risk check, workspace and fence
//! as the caller's `bash`, then the registry runs it.
use std::{path::PathBuf, sync::Arc, time::Duration};

use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::{
    background_processes::{BackgroundProcesses, Launch, ProcessView},
    caller::Caller,
    danger::{Chat, Guard, GuardPolicy},
    library::Library,
    safety::Safety,
    system_broker::{SharedSystemBroker, ShellExecRequest},
    AgentEngine,
};

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartProcess {
    #[serde(default)]
    pub operation_id: Option<String>,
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
        self.start_inner(caller, request, None).await
    }

    async fn start_inner(
        &self,
        caller: Option<&Caller>,
        request: StartProcess,
        operation: Option<(&sqlx::SqlitePool, &str)>,
    ) -> Result<ProcessView> {
        let command = request.command.trim().to_owned();
        if command.is_empty() {
            return Err(AppError::Validation("command is required".into()));
        }
        let permission_policy = if crate::approval_checkpoint::current()
            .is_some_and(|frame| frame.get("resume_request").is_some())
        {
            crate::caller::PermissionPolicy::Standard
        } else {
            self.guard.policy()
        };
        if crate::tools::bash::references_sensitive_file(&command)
            && permission_policy != crate::caller::PermissionPolicy::FullAccess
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
            permission_policy,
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
        let policy =
            GuardPolicy::from_snapshot(permission_policy, caller.permission_task.as_deref());
        self.safety
            .kill_switch
            .guard(crate::tools::bash::with_tool_execution_context(
                caller.context(),
                crate::approval_review::within_operation(
                    request
                        .operation_id
                        .clone()
                        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
                    self.guard.authorize_launch(
                        policy,
                        &caller.actor,
                        chat.as_ref(),
                        &command,
                        Some(&launch.workspace),
                        Some(&launch.cwd),
                        launch.fence.as_ref(),
                    ),
                ),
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
        if let Some((pool, id)) = operation {
            let claimed = sqlx::query("UPDATE process_start_operations SET state='claimed' WHERE operation_id=? AND state='pending'")
                .bind(id).execute(pool).await?;
            if claimed.rows_affected() != 1 {
                return Err(AppError::Validation(
                    "process start was already claimed; its outcome is unknown".into(),
                ));
            }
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
    /// Starts an agent CLI operation once, including across interrupted HTTP requests.
    pub async fn start_background_operation(
        &self,
        caller: &Caller,
        request: StartProcess,
    ) -> Result<serde_json::Value> {
        use std::sync::{Mutex, OnceLock, Weak};
        static LOCKS: OnceLock<
            Mutex<std::collections::HashMap<String, Weak<tokio::sync::Mutex<()>>>>,
        > = OnceLock::new();
        let id = request
            .operation_id
            .as_deref()
            .ok_or_else(|| AppError::Validation("operation ID required".into()))?;
        uuid::Uuid::parse_str(id)
            .map_err(|_| AppError::Validation("invalid operation ID".into()))?;
        let lock_key = caller
            .root_run
            .as_deref()
            .or(caller.run.as_deref())
            .unwrap_or(id);
        let lock = {
            let mut locks = LOCKS
                .get_or_init(Default::default)
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            locks.retain(|_, lock| lock.strong_count() > 0);
            if let Some(lock) = locks.get(lock_key).and_then(Weak::upgrade) {
                lock
            } else {
                let lock = Arc::new(tokio::sync::Mutex::new(()));
                locks.insert(lock_key.to_owned(), Arc::downgrade(&lock));
                lock
            }
        };
        let _guard = lock.lock().await;
        let caller_json =
            serde_json::to_string(caller).map_err(|e| AppError::Agent(e.to_string()))?;
        let request_json =
            serde_json::to_string(&request).map_err(|e| AppError::Agent(e.to_string()))?;
        sqlx::query("INSERT OR IGNORE INTO process_start_operations(operation_id,caller_json,request_json,state) VALUES(?,?,?,'pending')")
            .bind(id).bind(&caller_json).bind(&request_json).execute(&*self.pool).await?;
        let row = sqlx::query("SELECT caller_json,request_json,state,result_json FROM process_start_operations WHERE operation_id=?")
            .bind(id).fetch_one(&*self.pool).await?;
        if row.get::<String, _>("caller_json") != caller_json
            || row.get::<String, _>("request_json") != request_json
        {
            return Err(AppError::Validation(
                "process operation does not match its original caller and request".into(),
            ));
        }
        match row.get::<String, _>("state").as_str() {
            "done" => {
                return serde_json::from_str(&row.get::<String, _>("result_json"))
                    .map_err(|e| AppError::Agent(e.to_string()))
            }
            "failed" => return Err(AppError::Validation(row.get::<String, _>("result_json"))),
            "claimed" => {
                return Err(AppError::Validation(
                    "process start was already claimed; its outcome is unknown".into(),
                ))
            }
            _ => {}
        }
        let root_run = caller.root_run.as_deref().or(caller.run.as_deref());
        let store = crate::approval_checkpoint::ApprovalCheckpointStore::new(self.pool.clone());
        let saved = if let Some(run) = root_run {
            store.for_run(run).await?
        } else {
            None
        };
        let checkpoint = match saved {
            Some((mut checkpoint, input)) if contains_operation(&checkpoint, id) => {
                checkpoint["resume_request"] =
                    serde_json::to_value(input).map_err(|e| AppError::Agent(e.to_string()))?;
                Some(checkpoint)
            }
            Some(_) => {
                return Err(AppError::Conflict(
                    "another approval is already pending for this run".into(),
                ));
            }
            None => {
                crate::durable_shell::DurableShellStore::checkpoint_for_caller(
                    self.pool.clone(),
                    caller,
                )
                .await?
            }
        };
        let future = self.process_launcher.start_inner(
            Some(caller),
            request.clone(),
            Some((&self.pool, id)),
        );
        let result = if let Some(checkpoint) = checkpoint {
            let mut leaf = active_leaf(checkpoint);
            leaf["external_process"] =
                serde_json::json!({"operation_id":id,"caller":caller,"request":request});
            crate::approval_checkpoint::scope(leaf, future).await
        } else {
            future.await
        };
        match result {
            Ok(view) => {
                let value =
                    serde_json::to_value(view).map_err(|e| AppError::Agent(e.to_string()))?;
                sqlx::query("UPDATE process_start_operations SET state='done',result_json=? WHERE operation_id=? AND state='claimed'")
                    .bind(value.to_string()).bind(id).execute(&*self.pool).await?;
                Ok(value)
            }
            Err(error) => {
                sqlx::query("UPDATE process_start_operations SET state='failed',result_json=? WHERE operation_id=? AND state='pending'")
                    .bind(error.to_string()).bind(id).execute(&*self.pool).await?;
                Err(error)
            }
        }
    }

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

fn contains_operation(frame: &serde_json::Value, id: &str) -> bool {
    if frame["external_process"]["operation_id"].as_str() == Some(id) {
        return true;
    }
    frame["react"]["children"]
        .as_object()
        .is_some_and(|children| children.values().any(|child| contains_operation(child, id)))
}

fn active_leaf(mut frame: serde_json::Value) -> serde_json::Value {
    loop {
        let Some(key) = frame["active_call"].as_str().map(str::to_owned) else {
            break;
        };
        let Some(mut child) = frame["react"]["children"].get(&key).cloned() else {
            break;
        };
        if let Some(request) = frame.get("resume_request") {
            child["resume_request"] = request.clone();
        }
        child["__key"] = serde_json::Value::String(key);
        child["__parent"] = frame;
        frame = child;
    }
    frame
}
