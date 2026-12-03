//! Admitting a background process (ADR 0060): workspace resolution, credential-file check,
//! and process-registry execution.
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

use rushdino_common::{AppError, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::{
    background_processes::{BackgroundProcesses, Launch, ProcessView},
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
    pub(crate) operation_locks: Mutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>,
}

impl ProcessLauncher {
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
        if crate::tools::bash::references_sensitive_file(&command) {
            return Err(AppError::Validation(
                "Access denied: commands may not reference credential files.".into(),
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
                .admit(|| {
                    self.processes.start(Launch {
                        command,
                        cwd,
                        env: Vec::new(),
                        name: request.name,
                        lifetime,
                        idle_timeout,
                        owner: None,
                        tracer: self.tracer.clone(),
                    })
                })
                .await;
        };
        let workspace = caller
            .workspace
            .as_deref()
            .map_or_else(|| self.home.clone(), PathBuf::from);
        let shell = ShellExecRequest {
            command: command.clone(),
            workspace: workspace.clone(),
            runtime_home: self.home.clone(),
            workspace_fenced: caller.workspace_fenced,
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
        let launch = self.broker.prepare_shell(&shell).await?;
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
            .maintenance
            .admit(|| {
                self.processes.start(Launch {
                    command,
                    cwd: launch.cwd,
                    env: Vec::new(),
                    name: request.name,
                    lifetime,
                    idle_timeout,
                    owner: Some(caller.clone()),
                    tracer: self.tracer.clone(),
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
            let mut locks = self
                .process_launcher
                .operation_locks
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
        let result = self
            .process_launcher
            .start_inner(Some(caller), request.clone(), Some((&self.pool, id)))
            .await;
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
