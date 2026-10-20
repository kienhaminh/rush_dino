//! Durable execution of workflow-authored scripts through the command runtime.

use std::{
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use rushdino_agent::system_broker::{CodingAgentTask, ToolPermission};
use rushdino_common::{
    commands::{CommandError, CommandStatus, ErrorCode, PROTOCOL_VERSION},
    digest::sha256_hex,
    models::DESKTOP_CONVERSATION_ID,
    orchestration::WorkflowGraph,
    AppError, Result,
};
use rushdino_security::shell_danger::dangerous;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

use super::{
    process::{self, ProcessService},
    task::{self, TaskBinding},
    Caller, CommandHandler, CommandService, Invocation,
};

const WORKFLOW_CAPABILITIES: [&str; 13] = [
    "catalog.read",
    "exec.script",
    "exec.process",
    "execution.cancel",
    "execution.input",
    "artifact.read",
    "artifact.write",
    "files.read",
    "files.write",
    "workspace.read",
    "coding_agent.run",
    "environment.read",
    "environment.manage",
];
const VALIDATOR_CAPABILITIES: [&str; 10] = [
    "catalog.read",
    "exec.script",
    "exec.process",
    "execution.cancel",
    "execution.input",
    "artifact.read",
    "artifact.write",
    "files.read",
    "workspace.read",
    "environment.read",
];
pub(crate) const SCRIPT_RUNTIME_UNAVAILABLE: &str =
    "Enable and qualify the confined Supervisor process backend before running script Workflows.";
const SCRIPT_SOURCE_MAX: usize = 64 * 1024;
const SCRIPT_ARGUMENTS_MAX: usize = 64 * 1024;
const SCRIPT_WAIT_CHUNK_MS: u64 = 30_000;
const SCRIPT_OUTPUT_MAX: u64 = 32 * 1024;
const SCRIPT_CALLS_MAX: u64 = 64;
const FAILURE_DETAIL_CHARS: usize = 600;
const TASK_ADMISSIONS: i64 = 65;
const WORKFLOW_OUTCOME_LIMIT: usize = 32 * 1024;

pub(crate) struct CodingAgentRun;

/// Immutable inputs admitted for one workflow script stage.
pub(crate) struct WorkflowScriptRequest<'a> {
    pub owner: &'a str,
    pub workflow_id: &'a str,
    pub attempt_id: &'a str,
    pub project_id: &'a str,
    pub stage: &'a str,
    pub source: &'a str,
    pub input: Value,
    pub timeout: Duration,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CodingAgentArgs {
    agent: String,
    prompt: String,
    workspace_id: Option<String>,
    /// An environment of the Workflow or Task; the session works in its worktree.
    environment_id: Option<String>,
    cwd: Option<String>,
    resume_session_id: Option<String>,
    timeout_secs: Option<u64>,
}

struct Binding {
    owner_id: String,
    work_id: String,
    attempt_id: String,
    stage: String,
    project_id: String,
    task_id: String,
    request_id: String,
    source: String,
    source_sha256: String,
    input_json: String,
    input_sha256: String,
    state: String,
    execution_id: Option<String>,
    outcome: Option<Value>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScriptStatus {
    Succeeded,
    Failed,
    Unknown,
}

impl ScriptStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
        }
    }
}

struct WorkflowCancellationGuard {
    pool: Arc<SqlitePool>,
    processes: Arc<ProcessService>,
    cancellations: Arc<Mutex<std::collections::HashMap<String, tokio::sync::watch::Sender<bool>>>>,
    task_id: String,
    sender: tokio::sync::watch::Sender<bool>,
    armed: bool,
}

impl WorkflowCancellationGuard {
    fn disarm(&mut self) {
        self.armed = false;
        self.cancellations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.task_id);
    }

    async fn cancel(&mut self) -> rushdino_common::Result<()> {
        self.sender.send_replace(true);
        let result = cancel_task(&self.pool, &self.processes, &self.task_id).await;
        self.disarm();
        result
    }
}

impl Drop for WorkflowCancellationGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        self.sender.send_replace(true);
        let pool = self.pool.clone();
        let processes = self.processes.clone();
        let cancellations = self.cancellations.clone();
        let task_id = self.task_id.clone();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let _ = cancel_task(&pool, &processes, &task_id).await;
                cancellations
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .remove(&task_id);
            });
        }
    }
}

impl CommandService {
    /// Runs the source and input pinned to a workflow attempt/stage. A request
    /// identity is durable before the command runtime can launch the worker.
    pub(crate) async fn run_workflow_script(
        &self,
        request: WorkflowScriptRequest<'_>,
    ) -> Result<Value> {
        if !self.script_runtime_available() {
            return Err(AppError::Validation(SCRIPT_RUNTIME_UNAVAILABLE.into()));
        }
        let workflow_id = request.workflow_id;
        let attempt_id = request.attempt_id;
        let stage = request.stage;
        let source = request.source;
        let input = &request.input;
        let timeout = request.timeout;
        if source.len() > SCRIPT_SOURCE_MAX {
            return Err(AppError::Validation(format!(
                "workflow script exceeds {SCRIPT_SOURCE_MAX} bytes"
            )));
        }
        if workflow_id.trim().is_empty()
            || attempt_id.trim().is_empty()
            || stage.trim().is_empty()
            || stage.len() > 128
        {
            return Err(AppError::Validation(
                "workflow, attempt and stage identifiers must be non-empty; stage is at most 128 bytes"
                    .to_owned(),
            ));
        }
        if timeout.is_zero() {
            return Err(AppError::Validation(
                "workflow script timeout must be greater than zero".to_owned(),
            ));
        }
        if script_arguments(source, input, timeout).to_string().len() > SCRIPT_ARGUMENTS_MAX {
            return Err(AppError::Validation(format!(
                "workflow script source and input together exceed {SCRIPT_ARGUMENTS_MAX} bytes"
            )));
        }
        let input_json = input.to_string();
        if self
            .artifacts
            .redactor()
            .contains_credential_or_task_token(source.as_bytes())
            || self
                .artifacts
                .redactor()
                .contains_credential_or_task_token(input_json.as_bytes())
        {
            return Err(AppError::Validation(
                "workflow script source or input contains a configured secret and cannot be persisted".into(),
            ));
        }

        let binding = self
            .prepare_binding(&request)
            .await
            .map_err(|error| AppError::Agent(error.message))?;
        if let Some(outcome) = binding.outcome.clone() {
            return Ok(outcome);
        }
        if matches!(
            binding.state.as_str(),
            "succeeded" | "failed" | "unknown" | "cancelled" | "cancel_requested"
        ) {
            return Ok(status_outcome(
                binding.state.as_str(),
                binding.execution_id.as_deref(),
                Value::Null,
                Vec::new(),
                None,
            ));
        }

        let task = self
            .tasks
            .for_domain(&binding.task_id)
            .await
            .map_err(|error| AppError::Agent(error.message))?;
        let (sender, mut cancellation) = self.workflow_cancellation_channel(&binding.task_id);
        let mut guard = WorkflowCancellationGuard {
            pool: self.tasks.shared_pool(),
            processes: self.processes.clone(),
            cancellations: self.workflow_cancellations.clone(),
            task_id: binding.task_id.clone(),
            sender,
            armed: true,
        };

        let wait = tokio::time::timeout(timeout, self.run_and_wait(&binding, &task, timeout));
        tokio::pin!(wait);
        let completed = tokio::select! {
            result = &mut wait => Some(match result {
                Ok(result) => result,
                Err(_) => Err(CommandError::new(ErrorCode::Expired, "workflow script timed out")),
            }),
            changed = cancellation.changed() => {
                let _ = changed;
                None
            }
        };
        let Some(result) = completed else {
            let _ = guard.cancel().await;
            let outcome = status_outcome(
                "unknown",
                binding.execution_id.as_deref(),
                Value::Null,
                Vec::new(),
                Some("workflow attempt was cancelled while its script was running"),
            );
            let outcome = self
                .store_outcome(&binding, ScriptStatus::Unknown, &outcome)
                .await
                .map_err(|error| AppError::Agent(error.message))?;
            return Ok(outcome);
        };

        match result {
            Ok((status, outcome)) => {
                if status == ScriptStatus::Unknown {
                    let _ = guard.cancel().await;
                } else {
                    guard.disarm();
                }
                let outcome = self
                    .store_outcome(&binding, status, &outcome)
                    .await
                    .map_err(|error| AppError::Agent(error.message))?;
                Ok(outcome)
            }
            Err(error) => {
                let outcome = status_outcome(
                    "unknown",
                    binding.execution_id.as_deref(),
                    Value::Null,
                    Vec::new(),
                    Some(&error.message),
                );
                let outcome = self
                    .store_outcome(&binding, ScriptStatus::Unknown, &outcome)
                    .await
                    .map_err(|store| AppError::Agent(store.message))?;
                let _ = guard.cancel().await;
                Ok(outcome)
            }
        }
    }

    /// Script Workflows run only inside the qualified Supervisor process backend.
    pub(crate) fn script_runtime_available(&self) -> bool {
        self.processes.backend.available()
    }

    /// The coding agents `coding_agent.run` can start on this host.
    pub(crate) async fn workflow_coding_agents(&self) -> Vec<String> {
        match self.workflow_broker.get() {
            Some(broker) => broker.workflow_coding_agents().await,
            None => Vec::new(),
        }
    }

    /// Requests cancellation of all script tasks bound to a Work.
    pub(crate) async fn cancel_workflow_scripts(&self, workflow_id: &str) -> Result<()> {
        let task_ids: Vec<String> = sqlx::query_scalar(
            "SELECT task_id FROM workflow_script_bindings WHERE work_id = ? \
             AND state IN ('prepared', 'running', 'cancel_requested')",
        )
        .bind(workflow_id)
        .fetch_all(self.tasks.pool())
        .await?;
        for task_id in task_ids {
            self.cancel_bound_task(&task_id).await?;
        }
        Ok(())
    }

    /// Settles workflow bindings that survived a previous server process.
    /// A launch receipt is enough to classify the script as unknown; a
    /// prepared row without a receipt is safe to classify as cancelled.
    pub(crate) async fn recover_workflow_scripts(&self) -> Result<()> {
        let task_ids: Vec<String> = sqlx::query_scalar(
            "SELECT task_id FROM workflow_script_bindings \
             WHERE state IN ('prepared','running','cancel_requested') ORDER BY created_at,task_id",
        )
        .fetch_all(self.tasks.pool())
        .await?;
        for task_id in task_ids {
            self.cancel_bound_task(&task_id).await?;
        }
        Ok(())
    }

    /// Used by the system broker to recognize the one command task whose
    /// coding-agent access is bound to the named running workflow attempt.
    pub(crate) async fn workflow_coding_binding(
        &self,
        run_id: &str,
        workflow_id: &str,
        attempt_id: &str,
    ) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM workflow_script_bindings b \
             JOIN command_tasks t ON t.id = b.task_id \
             JOIN workflow_attempts a ON a.attempt_id = b.attempt_id \
             JOIN works w ON w.work_id = b.work_id AND w.owner_id = b.owner_id \
             JOIN work_project_context p ON p.work_id = w.work_id \
             WHERE t.run_id = ? AND b.work_id = ? AND b.attempt_id = ? \
               AND b.owner_id = t.owner_id AND b.project_id = t.project_id \
               AND b.work_id = a.work_id AND p.project_id = b.project_id \
               AND t.state = 'running' AND b.state = 'running' \
               AND a.status = 'running' AND w.state IN ('executing','waiting_for_input') AND w.reason <> 'deleted')",
        )
        .bind(run_id)
        .bind(workflow_id)
        .bind(attempt_id)
        .fetch_one(self.tasks.pool())
        .await?)
    }

    /// Context is assembled from the persisted binding; it cannot be chosen
    /// by workflow-authored source or input.
    pub(crate) async fn workflow_script_context(
        &self,
        task_id: &str,
    ) -> std::result::Result<Option<Value>, CommandError> {
        // Workflow scripts run on command tasks, while the product Task lives in
        // the Task orchestration tables. Prefer the adaptive batch binding and
        // retain the legacy phase binding for older fixed plans.
        let row = sqlx::query(
            "SELECT b.owner_id,b.work_id,b.attempt_id,b.stage,b.project_id,b.task_id,b.input_json, \
             a.revision_id,batch.phase_id,batch.ordinal AS batch_ordinal, \
             t.task_id AS product_task_id,t.title,t.request,t.criteria_json \
             FROM workflow_script_bindings b \
             JOIN works w ON w.work_id = b.work_id AND w.owner_id = b.owner_id \
             JOIN workflow_attempts a ON a.attempt_id = b.attempt_id AND a.work_id = b.work_id \
               AND a.owner_id = b.owner_id \
             JOIN task_script_batches batch ON batch.workflow_id = b.work_id \
               AND batch.owner_id = b.owner_id \
             JOIN task_phases phase ON phase.phase_id = batch.phase_id \
               AND phase.owner_id = batch.owner_id AND phase.task_id = batch.task_id \
             JOIN tasks t ON t.owner_id = batch.owner_id AND t.task_id = batch.task_id \
             JOIN work_project_context p ON p.work_id = w.work_id \
             WHERE b.task_id = ? AND p.project_id = b.project_id \
               AND t.project_id = b.project_id AND b.state IN ('prepared','running') \
               AND a.status = 'running' AND w.state IN ('executing','waiting_for_input') AND w.reason <> 'deleted'",
        )
        .bind(task_id)
        .fetch_optional(self.tasks.pool())
        .await
        .map_err(|error| {
            tracing::error!(%error, "workflow script context lookup failed");
            CommandError::new(ErrorCode::ExecutionFailed, "workflow context lookup failed")
        })?;
        let row = match row {
            Some(row) => Some(row),
            None => sqlx::query(
                "SELECT b.owner_id,b.work_id,b.attempt_id,b.stage,b.project_id,b.task_id,b.input_json, \
                 a.revision_id,phase.phase_id,NULL AS batch_ordinal, \
                 t.task_id AS product_task_id,t.title,t.request,t.criteria_json \
                 FROM workflow_script_bindings b \
                 JOIN works w ON w.work_id = b.work_id AND w.owner_id = b.owner_id \
                 JOIN workflow_attempts a ON a.attempt_id = b.attempt_id AND a.work_id = b.work_id \
                   AND a.owner_id = b.owner_id \
                 JOIN task_phases phase ON phase.workflow_id = b.work_id \
                   AND phase.owner_id = b.owner_id \
                 JOIN tasks t ON t.owner_id = phase.owner_id AND t.task_id = phase.task_id \
                 JOIN work_project_context p ON p.work_id = w.work_id \
                 WHERE b.task_id = ? AND p.project_id = b.project_id \
                   AND t.project_id = b.project_id AND b.state IN ('prepared','running') \
                   AND a.status = 'running' AND w.state IN ('executing','waiting_for_input') AND w.reason <> 'deleted' \
                   AND NOT EXISTS (SELECT 1 FROM task_script_batches batch \
                     WHERE batch.workflow_id = b.work_id AND batch.owner_id = b.owner_id) ",
            )
            .bind(task_id)
            .fetch_optional(self.tasks.pool())
            .await
            .map_err(|error| {
                tracing::error!(%error, "legacy workflow context lookup failed");
                CommandError::new(ErrorCode::ExecutionFailed, "workflow context lookup failed")
            })?,
        };
        let Some(row) = row else {
            return Ok(None);
        };
        let work_id: String = row.get("work_id");
        let attempt_id: String = row.get("attempt_id");
        let owner_id: String = row.get("owner_id");
        let stage: String = row.get("stage");
        let project_id: String = row.get("project_id");
        let input: Value =
            serde_json::from_str(&row.get::<String, _>("input_json")).unwrap_or(Value::Null);
        let task_id: String = row.get("product_task_id");
        let task_title: String = row.get("title");
        let request: String = row.get("request");
        let criteria: Vec<String> = serde_json::from_str(&row.get::<String, _>("criteria_json"))
            .map_err(|error| {
                tracing::error!(%error, "stored Task criteria are unreadable");
                CommandError::new(
                    ErrorCode::ExecutionFailed,
                    "workflow Task context is unavailable",
                )
            })?;
        let phase_id: String = row.get("phase_id");
        let batch_ordinal: Option<i64> = row.get("batch_ordinal");
        let revision_id: String = row.get("revision_id");
        let workspace_id: Option<String> = match input["workspaceId"].as_str() {
            Some(requested) => sqlx::query_scalar(
                "SELECT id FROM project_folders WHERE id = ? AND project_id = ?",
            )
            .bind(requested)
            .bind(&project_id)
            .fetch_optional(self.tasks.pool())
            .await,
            None => sqlx::query_scalar(
                "SELECT id FROM project_folders WHERE project_id = ? ORDER BY created_at,id LIMIT 1",
            )
            .bind(&project_id)
            .fetch_optional(self.tasks.pool())
            .await,
        }
        .map_err(|error| {
            tracing::error!(%error, "workflow workspace lookup failed");
            CommandError::new(ErrorCode::ExecutionFailed, "workflow workspace lookup failed")
        })?;

        let current = sqlx::query(
            "SELECT r.graph_json,a.node_id,a.output,a.output_digest,a.node_validation_json \
             FROM workflow_attempts a JOIN workflow_revisions r \
               ON r.revision_id = a.revision_id AND r.work_id = a.work_id \
               AND r.owner_id = a.owner_id \
             WHERE a.owner_id = ? AND a.work_id = ? AND a.revision_id = ? \
               AND a.status = 'succeeded' AND a.node_id <> '__verify' \
             ORDER BY a.ordinal,a.node_id",
        )
        .bind(&owner_id)
        .bind(&work_id)
        .bind(&revision_id)
        .fetch_all(self.tasks.pool())
        .await
        .map_err(|error| {
            tracing::error!(%error, "current revision output lookup failed");
            CommandError::new(
                ErrorCode::ExecutionFailed,
                "workflow outputs are unavailable",
            )
        })?;
        let mut previous_outputs = serde_json::Map::new();
        insert_validated_outputs(current, None, &mut previous_outputs);

        if let Some(batch_ordinal) = batch_ordinal {
            let prior = sqlx::query(
                "SELECT batch.ordinal,r.graph_json,a.node_id,a.output, \
                 a.output_digest,a.node_validation_json \
                 FROM task_script_batches current \
                 JOIN task_script_batches batch ON batch.phase_id = current.phase_id \
                   AND batch.ordinal < current.ordinal \
                 JOIN workflow_revisions r ON r.work_id = batch.workflow_id \
                   AND r.owner_id = batch.owner_id \
                   AND r.ordinal = (SELECT MAX(latest.ordinal) FROM workflow_revisions latest \
                     WHERE latest.work_id = batch.workflow_id AND latest.owner_id = batch.owner_id) \
                 JOIN workflow_attempts a ON a.revision_id = r.revision_id \
                   AND a.work_id = batch.workflow_id AND a.owner_id = batch.owner_id \
                 WHERE current.phase_id = ? AND current.ordinal = ? \
                   AND current.workflow_id = ? AND a.status = 'succeeded' \
                   AND a.node_id <> '__verify' \
                 ORDER BY batch.ordinal,a.ordinal,a.node_id",
            )
            .bind(&phase_id)
            .bind(batch_ordinal)
            .bind(&work_id)
            .fetch_all(self.tasks.pool())
            .await
            .map_err(|error| {
                tracing::error!(%error, "prior workflow batch output lookup failed");
                CommandError::new(ErrorCode::ExecutionFailed, "prior workflow outputs are unavailable")
            })?;
            insert_validated_outputs(prior, Some("ordinal"), &mut previous_outputs);
        }

        Ok(Some(json!({
            "workflowId": work_id,
            "attemptId": attempt_id,
            "stage": stage,
            "projectId": project_id,
            "workspaceId": workspace_id,
            "phaseId": phase_id,
            "batchOrdinal": batch_ordinal,
            "task": {"id": task_id, "title": task_title, "request": request, "criteria": criteria},
            "previousOutputs": previous_outputs,
        })))
    }

    fn workflow_cancellation_channel(
        &self,
        task_id: &str,
    ) -> (
        tokio::sync::watch::Sender<bool>,
        tokio::sync::watch::Receiver<bool>,
    ) {
        let mut cancellations = self
            .workflow_cancellations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let sender = cancellations
            .entry(task_id.to_owned())
            .or_insert_with(|| tokio::sync::watch::channel(false).0)
            .clone();
        let receiver = sender.subscribe();
        (sender, receiver)
    }

    async fn run_and_wait(
        &self,
        binding: &Binding,
        task: &TaskBinding,
        timeout: Duration,
    ) -> std::result::Result<(ScriptStatus, Value), CommandError> {
        let until = tokio::time::Instant::now() + timeout;
        if sha256_hex(binding.source.as_bytes()) != binding.source_sha256 {
            return Err(CommandError::new(
                ErrorCode::ExecutionFailed,
                "pinned workflow source digest changed",
            ));
        }
        let input: Value = serde_json::from_str(&binding.input_json).map_err(|_| {
            CommandError::new(
                ErrorCode::ExecutionFailed,
                "pinned workflow input is unreadable",
            )
        })?;
        if sha256_hex(binding.input_json.as_bytes()) != binding.input_sha256 {
            return Err(CommandError::new(
                ErrorCode::ExecutionFailed,
                "pinned workflow input digest changed",
            ));
        }
        // The worker can call back before exec.script returns its handle.
        // Publish the live binding before launch so those calls see it.
        let active = sqlx::query(
            "UPDATE workflow_script_bindings SET state='running',updated_at=? \
             WHERE attempt_id=? AND stage=? AND owner_id=? AND state IN ('prepared','running')",
        )
        .bind(task::now())
        .bind(&binding.attempt_id)
        .bind(&binding.stage)
        .bind(&binding.owner_id)
        .execute(self.tasks.pool())
        .await
        .map_err(store_error)?;
        if active.rows_affected() != 1 {
            return Err(CommandError::new(
                ErrorCode::TaskInactive,
                "workflow script binding is no longer active",
            ));
        }
        let launch = self
            .invoke_workflow_task(
                task,
                "exec.script",
                &binding.request_id,
                script_arguments(&binding.source, &input, timeout),
            )
            .await;
        if launch.status == CommandStatus::Unknown {
            return Ok((
                ScriptStatus::Unknown,
                status_outcome(
                    "unknown",
                    launch.execution_id.as_deref(),
                    Value::Null,
                    Vec::new(),
                    launch.error.as_ref().map(|e| e.message.as_str()),
                ),
            ));
        }
        if launch.status != CommandStatus::Accepted {
            let status = if launch
                .error
                .as_ref()
                .is_some_and(|e| e.details["state"] == "unknown")
            {
                ScriptStatus::Unknown
            } else {
                ScriptStatus::Failed
            };
            return Ok((
                status,
                status_outcome(
                    status.as_str(),
                    launch.execution_id.as_deref(),
                    Value::Null,
                    Vec::new(),
                    launch.error.as_ref().map(|e| e.message.as_str()),
                ),
            ));
        }
        let execution_id = launch.execution_id.ok_or_else(|| {
            CommandError::new(
                ErrorCode::ExecutionFailed,
                "script receipt has no execution id",
            )
        })?;
        self.update_binding_execution(binding, &execution_id)
            .await?;

        let mut snapshot = self
            .wait_for_execution(task, &binding.request_id, &execution_id, until)
            .await?;
        let mut script = snapshot["script"].clone();
        if !script.is_object() {
            return Ok((
                ScriptStatus::Unknown,
                status_outcome(
                    "unknown",
                    Some(&execution_id),
                    Value::Null,
                    Vec::new(),
                    Some("script outcome was not persisted"),
                ),
            ));
        }

        let children = script["children"].as_array().cloned().unwrap_or_default();
        for child in &children {
            if child["status"] != "accepted" {
                continue;
            }
            let Some(child_id) = child["executionId"].as_str() else {
                return Ok((
                    ScriptStatus::Unknown,
                    status_outcome(
                        "unknown",
                        Some(&execution_id),
                        script["value"].clone(),
                        children.clone(),
                        Some("accepted child has no execution id"),
                    ),
                ));
            };
            let Some(state) = child["executionState"].as_str() else {
                return Ok((
                    ScriptStatus::Unknown,
                    status_outcome(
                        "unknown",
                        Some(&execution_id),
                        script["value"].clone(),
                        children.clone(),
                        Some("accepted child has no persisted state"),
                    ),
                ));
            };
            if process::TERMINAL.contains(&state) {
                continue;
            }
            self.wait_for_execution(task, &binding.request_id, child_id, until)
                .await?;
        }

        snapshot = self
            .execution_snapshot(task, &binding.request_id, &execution_id)
            .await?;
        script = snapshot["script"].clone();
        let children = script["children"].as_array().cloned().unwrap_or_default();
        let (status, error) = classify_script(
            snapshot["state"].as_str().unwrap_or("unknown"),
            script["completion"].as_str().unwrap_or("unknown"),
            &children,
        );
        let error = error.map(|error| match status {
            ScriptStatus::Failed => {
                let mut detail = Value::String(failure_detail(error, &script));
                self.artifacts.redactor().redact_value(&mut detail);
                detail.as_str().unwrap_or(error).to_owned()
            }
            _ => error.to_owned(),
        });
        let outcome = status_outcome(
            status.as_str(),
            Some(&execution_id),
            script["value"].clone(),
            children,
            error.as_deref(),
        );
        Ok((status, outcome))
    }

    async fn invoke_workflow_task(
        &self,
        task: &TaskBinding,
        command_id: &str,
        request_id: &str,
        arguments: Value,
    ) -> rushdino_common::commands::CommandResult {
        let contract_version = self
            .registry
            .catalog()
            .command(command_id)
            .map_or(1, |contract| contract.contract_version);
        self.invoke(
            &Caller::Task(task.clone()),
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "commandId": command_id,
                "contractVersion": contract_version,
                "requestId": request_id,
                "taskId": task.task_id,
                "arguments": arguments,
            }),
        )
        .await
    }

    async fn wait_for_execution(
        &self,
        task: &TaskBinding,
        request_base: &str,
        execution_id: &str,
        until: tokio::time::Instant,
    ) -> std::result::Result<Value, CommandError> {
        let mut cursor = 0i64;
        let mut sequence = 0u32;
        loop {
            let remaining = until.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(CommandError::new(
                    ErrorCode::Expired,
                    "workflow script timed out",
                ));
            }
            sequence += 1;
            let execution_key = sha256_hex(execution_id.as_bytes());
            let request_id = format!("{request_base}:wait:{}:{sequence}", &execution_key[..12]);
            let result = self
                .invoke_workflow_task(
                    task,
                    "execution.wait",
                    &request_id,
                    json!({
                        "executionId": execution_id,
                        "cursor": cursor,
                        "timeoutMs": u64::try_from(remaining.as_millis()).unwrap_or(u64::MAX).clamp(1, SCRIPT_WAIT_CHUNK_MS),
                    }),
                )
                .await;
            if result.status != CommandStatus::Succeeded {
                return Err(result.error.unwrap_or_else(|| {
                    CommandError::new(ErrorCode::ExecutionFailed, "workflow execution wait failed")
                }));
            }
            cursor = result.data["cursor"].as_i64().unwrap_or(cursor);
            let state = result.data["state"].as_str().unwrap_or("unknown");
            if process::TERMINAL.contains(&state) {
                return Ok(result.data);
            }
        }
    }

    async fn execution_snapshot(
        &self,
        task: &TaskBinding,
        request_base: &str,
        execution_id: &str,
    ) -> std::result::Result<Value, CommandError> {
        let result = self
            .invoke_workflow_task(
                task,
                "execution.get",
                &format!("{request_base}:get"),
                json!({"executionId": execution_id}),
            )
            .await;
        if result.status == CommandStatus::Succeeded {
            Ok(result.data)
        } else {
            Err(result.error.unwrap_or_else(|| {
                CommandError::new(
                    ErrorCode::ExecutionFailed,
                    "workflow execution lookup failed",
                )
            }))
        }
    }

    async fn update_binding_execution(
        &self,
        binding: &Binding,
        execution_id: &str,
    ) -> std::result::Result<(), CommandError> {
        sqlx::query(
            "UPDATE workflow_script_bindings SET execution_id = ?,state = 'running',updated_at = ? \
             WHERE attempt_id = ? AND stage = ? AND state IN ('prepared','running') \
             AND (execution_id IS NULL OR execution_id = ?)",
        )
        .bind(execution_id)
        .bind(task::now())
        .bind(&binding.attempt_id)
        .bind(&binding.stage)
        .bind(execution_id)
        .execute(self.tasks.pool())
        .await
        .map_err(store_error)?;
        Ok(())
    }

    async fn store_outcome(
        &self,
        binding: &Binding,
        status: ScriptStatus,
        outcome: &Value,
    ) -> std::result::Result<Value, CommandError> {
        let state = status.as_str();
        let now = task::now();
        let mut tx = self
            .tasks
            .pool()
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(store_error)?;
        sqlx::query(
            "UPDATE workflow_script_bindings SET state = ?,outcome_json = ?,updated_at = ? \
             WHERE attempt_id = ? AND stage = ? AND (state IN ('prepared','running') \
               OR (state = 'unknown' AND ? = 'unknown' AND outcome_json IS NULL))",
        )
        .bind(state)
        .bind(outcome.to_string())
        .bind(&now)
        .bind(&binding.attempt_id)
        .bind(&binding.stage)
        .bind(state)
        .execute(&mut *tx)
        .await
        .map_err(store_error)?;
        let row = sqlx::query(
            "SELECT state,execution_id,outcome_json,task_id FROM workflow_script_bindings \
             WHERE attempt_id = ? AND stage = ?",
        )
        .bind(&binding.attempt_id)
        .bind(&binding.stage)
        .fetch_optional(&mut *tx)
        .await
        .map_err(store_error)?
        .ok_or_else(|| {
            CommandError::new(ErrorCode::NotFound, "workflow script binding disappeared")
        })?;
        let persisted_state: String = row.get("state");
        let task_id: String = row.get("task_id");
        let command_state = match persisted_state.as_str() {
            "succeeded" | "failed" | "unknown" | "cancelled" => persisted_state.as_str(),
            _ => {
                return Err(CommandError::new(
                    ErrorCode::ExecutionFailed,
                    "workflow script outcome was not durably settled",
                ));
            }
        };
        sqlx::query(
            "UPDATE command_tasks SET state = ?,version = version + 1,updated_at = ? \
             WHERE id = ? AND state <> ?",
        )
        .bind(command_state)
        .bind(&now)
        .bind(&task_id)
        .bind(command_state)
        .execute(&mut *tx)
        .await
        .map_err(store_error)?;
        sqlx::query(
            "UPDATE command_task_grants SET revoked_at = COALESCE(revoked_at, ?), \
             version = version + 1,updated_at = ? WHERE task_id = ? AND revoked_at IS NULL",
        )
        .bind(&now)
        .bind(&now)
        .bind(&task_id)
        .execute(&mut *tx)
        .await
        .map_err(store_error)?;
        let saved_outcome = row
            .get::<Option<String>, _>("outcome_json")
            .and_then(|text| serde_json::from_str(&text).ok());
        let execution_id: Option<String> = row.get("execution_id");
        tx.commit().await.map_err(store_error)?;
        Ok(saved_outcome.unwrap_or_else(|| {
            status_outcome(
                &persisted_state,
                execution_id.as_deref(),
                Value::Null,
                Vec::new(),
                None,
            )
        }))
    }

    async fn cancel_bound_task(&self, task_id: &str) -> rushdino_common::Result<()> {
        if let Some(sender) = self
            .workflow_cancellations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(task_id)
            .cloned()
        {
            sender.send_replace(true);
        }
        cancel_task(self.tasks.pool(), &self.processes, task_id).await
    }
}

impl CommandService {
    async fn prepare_binding(
        &self,
        request: &WorkflowScriptRequest<'_>,
    ) -> std::result::Result<Binding, CommandError> {
        let owner = request.owner;
        let workflow_id = request.workflow_id;
        let attempt_id = request.attempt_id;
        let project_id = request.project_id;
        let stage = request.stage;
        let source = request.source;
        let input = &request.input;
        let timeout = request.timeout;
        let pool = self.tasks.pool();
        let input_json = input.to_string();
        let source_sha256 = sha256_hex(source.as_bytes());
        let input_sha256 = sha256_hex(input_json.as_bytes());
        let mut tx = pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(store_error)?;
        let work = sqlx::query(
            "SELECT w.deadline_at,w.conversation_id,w.state,w.reason,a.status \
             FROM works w JOIN work_project_context p ON p.work_id = w.work_id \
             JOIN workflow_attempts a ON a.work_id = w.work_id \
             WHERE w.owner_id = ? AND w.work_id = ? AND p.project_id = ? \
               AND a.owner_id = w.owner_id AND a.attempt_id = ?",
        )
        .bind(owner)
        .bind(workflow_id)
        .bind(project_id)
        .bind(attempt_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(store_error)?
        .ok_or_else(|| {
            CommandError::new(
                ErrorCode::ProjectMismatch,
                "workflow attempt is not bound to the requested owner and Project",
            )
            .with_details(json!({"workflowId": workflow_id, "attemptId": attempt_id, "projectId": project_id}))
        })?;
        let request_digest = sha256_hex(format!("{owner}\0{workflow_id}\0{attempt_id}\0{stage}"));
        let request_id = format!("workflow-script:{request_digest}");
        if let Some(row) = sqlx::query(
            "SELECT b.* FROM workflow_script_bindings b WHERE b.attempt_id = ? AND b.stage = ?",
        )
        .bind(attempt_id)
        .bind(stage)
        .fetch_optional(&mut *tx)
        .await
        .map_err(store_error)?
        {
            let mut binding = binding_row(&row);
            if binding.owner_id != owner
                || binding.work_id != workflow_id
                || binding.project_id != project_id
                || binding.source != source
                || binding.input_json != input_json
                || binding.source_sha256 != source_sha256
                || binding.input_sha256 != input_sha256
            {
                return Err(CommandError::new(
                    ErrorCode::RequestConflict,
                    "workflow attempt stage was already pinned to different source or input",
                )
                .with_details(
                    json!({"workflowId": workflow_id, "attemptId": attempt_id, "stage": stage}),
                ));
            }
            let workflow_active = attempt_live(&work.get::<String, _>("state"))
                && work.get::<String, _>("reason") != "deleted"
                && work.get::<String, _>("status") == "running";
            let task_live: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM command_tasks t JOIN command_task_grants g \
                 ON g.task_id = t.id WHERE t.id = ? AND t.state = 'running' \
                 AND g.revoked_at IS NULL AND g.expires_at > ?)",
            )
            .bind(&binding.task_id)
            .bind(task::now())
            .fetch_one(&mut *tx)
            .await
            .map_err(store_error)?;
            if matches!(
                binding.state.as_str(),
                "prepared" | "running" | "cancel_requested"
            ) && (!workflow_active || !task_live)
            {
                let has_invocation: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM command_invocations WHERE task_id = ? AND request_id = ?)",
                )
                .bind(&binding.task_id)
                .bind(&binding.request_id)
                .fetch_one(&mut *tx)
                .await
                .map_err(store_error)?;
                let state = if has_invocation || binding.execution_id.is_some() {
                    "unknown"
                } else {
                    "cancelled"
                };
                let outcome = status_outcome(
                    state,
                    binding.execution_id.as_deref(),
                    Value::Null,
                    Vec::new(),
                    Some("workflow script did not settle before its binding became inactive"),
                );
                sqlx::query(
                    "UPDATE workflow_script_bindings SET state = ?,outcome_json = COALESCE(outcome_json,?),updated_at = ? \
                     WHERE attempt_id = ? AND stage = ? AND state IN ('prepared','running','cancel_requested')",
                )
                .bind(state)
                .bind(outcome.to_string())
                .bind(task::now())
                .bind(attempt_id)
                .bind(stage)
                .execute(&mut *tx)
                .await
                .map_err(store_error)?;
                binding.state = state.to_owned();
                binding.outcome = Some(outcome);
            }
            tx.commit().await.map_err(store_error)?;
            return Ok(binding);
        }

        if !attempt_live(&work.get::<String, _>("state"))
            || work.get::<String, _>("reason") == "deleted"
            || work.get::<String, _>("status") != "running"
        {
            return Err(CommandError::new(
                ErrorCode::TaskInactive,
                "workflow and attempt must be running before a script can be admitted",
            ));
        }

        let task_id = format!("task_workflow_{}", uuid::Uuid::new_v4().simple());
        let run_id = format!("workflow_script_{}", uuid::Uuid::new_v4().simple());
        let now = task::now();
        let work_deadline: String = work.get("deadline_at");
        let work_deadline = chrono::DateTime::parse_from_rfc3339(&work_deadline)
            .map(|deadline| deadline.with_timezone(&chrono::Utc))
            .unwrap_or_else(|_| chrono::Utc::now());
        let deadline = (chrono::Utc::now()
            + chrono::Duration::from_std(timeout).unwrap_or_default())
        .min(work_deadline);
        if deadline <= chrono::Utc::now() {
            return Err(CommandError::new(
                ErrorCode::Expired,
                "the workflow deadline has passed",
            ));
        }
        let deadline = deadline.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let conversation_id = work
            .get::<Option<String>, _>("conversation_id")
            .unwrap_or_else(|| DESKTOP_CONVERSATION_ID.to_owned());
        let capabilities: Vec<&str> = if is_validator_stage(stage) {
            VALIDATOR_CAPABILITIES.to_vec()
        } else {
            WORKFLOW_CAPABILITIES.to_vec()
        };
        let catalog = self.registry.catalog();
        sqlx::query(
            "INSERT INTO command_tasks (id,owner_id,project_id,conversation_id,run_id,admitted_by, \
             objective,mode,state,max_admissions,deadline_at,catalog_version,catalog_hash,created_at,updated_at) \
             VALUES (?,?,?,?,?,'broker',?,'auto','running',?,?,?,?,?,?)",
        )
        .bind(&task_id)
        .bind(owner)
        .bind(project_id)
        .bind(&conversation_id)
        .bind(&run_id)
        .bind(format!("Workflow {workflow_id}, attempt {attempt_id}, stage {stage}"))
        .bind(TASK_ADMISSIONS)
        .bind(&deadline)
        .bind(i64::from(catalog.catalog_version))
        .bind(catalog.hash())
        .bind(&now)
        .bind(&now)
        .execute(&mut *tx)
        .await
        .map_err(store_error)?;
        sqlx::query(
            "INSERT INTO command_task_grants (task_id,capabilities,expires_at,created_at,updated_at) \
             VALUES (?,?,?,?,?)",
        )
        .bind(&task_id)
        .bind(serde_json::to_string(&capabilities).unwrap_or_else(|_| "[]".to_owned()))
        .bind(&deadline)
        .bind(&now)
        .bind(&now)
        .execute(&mut *tx)
        .await
        .map_err(store_error)?;
        sqlx::query(
            "INSERT INTO workflow_script_bindings (attempt_id,owner_id,work_id,stage,project_id, \
             task_id,request_id,source,source_sha256,input_json,input_sha256,state,created_at,updated_at) \
             VALUES (?,?,?,?,?,?,?,?,?,?,?,'prepared',?,?)",
        )
        .bind(attempt_id)
        .bind(owner)
        .bind(workflow_id)
        .bind(stage)
        .bind(project_id)
        .bind(&task_id)
        .bind(&request_id)
        .bind(source)
        .bind(&source_sha256)
        .bind(&input_json)
        .bind(&input_sha256)
        .bind(&now)
        .bind(&now)
        .execute(&mut *tx)
        .await
        .map_err(store_error)?;
        tx.commit().await.map_err(store_error)?;

        Ok(Binding {
            owner_id: owner.to_owned(),
            work_id: workflow_id.to_owned(),
            attempt_id: attempt_id.to_owned(),
            stage: stage.to_owned(),
            project_id: project_id.to_owned(),
            task_id,
            request_id,
            source: source.to_owned(),
            source_sha256,
            input_json,
            input_sha256,
            state: "prepared".to_owned(),
            execution_id: None,
            outcome: None,
        })
    }
}

fn binding_row(row: &sqlx::sqlite::SqliteRow) -> Binding {
    Binding {
        owner_id: row.get("owner_id"),
        work_id: row.get("work_id"),
        attempt_id: row.get("attempt_id"),
        stage: row.get("stage"),
        project_id: row.get("project_id"),
        task_id: row.get("task_id"),
        request_id: row.get("request_id"),
        source: row.get("source"),
        source_sha256: row.get("source_sha256"),
        input_json: row.get("input_json"),
        input_sha256: row.get("input_sha256"),
        state: row.get("state"),
        execution_id: row.get("execution_id"),
        outcome: row
            .get::<Option<String>, _>("outcome_json")
            .and_then(|text| serde_json::from_str(&text).ok()),
    }
}

fn status_outcome(
    status: &str,
    execution_id: Option<&str>,
    value: Value,
    children: Vec<Value>,
    error: Option<&str>,
) -> Value {
    let mut outcome = json!({
        "status": status,
        "executionId": execution_id,
        "value": value,
        "children": children,
    });
    if let Some(error) = error {
        outcome["error"] = json!(error);
    }
    outcome
}

/// Adds only immutable, validated script outputs. Outputs remain their stored
/// JSON text so callers see the same representation used by Workflow edges and
/// validator evidence.
fn insert_validated_outputs(
    rows: Vec<sqlx::sqlite::SqliteRow>,
    batch_ordinal_column: Option<&str>,
    outputs: &mut serde_json::Map<String, Value>,
) {
    for row in rows {
        let graph_json: String = row.get("graph_json");
        let Ok(graph) = serde_json::from_str::<WorkflowGraph>(&graph_json) else {
            continue;
        };
        if graph.schema_version != 4 {
            continue;
        }
        let node_id: String = row.get("node_id");
        let Some(node) = graph.nodes.iter().find(|node| node.id == node_id) else {
            continue;
        };
        let Some(validator) = node.validator.as_ref() else {
            continue;
        };
        let Some(output) = row.get::<Option<String>, _>("output") else {
            continue;
        };
        let Some(digest) =
            rushdino_common::orchestration::command_digest("graph_output", &output).ok()
        else {
            continue;
        };
        if row.get::<Option<String>, _>("output_digest").as_deref() != Some(digest.as_str())
            || rushdino_common::orchestration::validate_workflow_node_output(node, &output).is_err()
        {
            continue;
        }
        let candidate_inputs = json!({"outputs": {node_id.clone(): output}});
        let Some(report) = row.get::<Option<String>, _>("node_validation_json") else {
            continue;
        };
        if !crate::orchestration::validator_passed(&report, &validator.criteria, &candidate_inputs)
        {
            continue;
        }

        let key = if let Some(column) = batch_ordinal_column {
            let ordinal: i64 = row.get(column);
            format!("batch{ordinal}_{node_id}")
        } else {
            node_id
        };
        let previous = outputs.insert(key.clone(), json!(output));
        if Value::Object(outputs.clone()).to_string().len() > WORKFLOW_OUTCOME_LIMIT {
            outputs.remove(&key);
            if let Some(previous) = previous {
                outputs.insert(key, previous);
            }
        }
    }
}

/// A child whose effect is unknown keeps the script unknown, so a retry never
/// repeats an effect that may already have happened (ADR 0028).
fn classify_script(
    parent_state: &str,
    completion: &str,
    children: &[Value],
) -> (ScriptStatus, Option<&'static str>) {
    let unsettled = children.iter().any(|child| {
        child["status"] == "pending"
            || child["status"] == "unknown"
            || matches!(
                child["executionState"].as_str(),
                Some("queued" | "running" | "cancel_requested" | "unknown")
            )
    });
    let failed = children.iter().any(|child| {
        child["status"] == "failed"
            || matches!(
                child["executionState"].as_str(),
                Some("failed" | "expired" | "cancelled")
            )
    });
    if parent_state == "unknown" || unsettled {
        (
            ScriptStatus::Unknown,
            Some("script or a required child has an unknown or unsettled effect"),
        )
    } else if parent_state != "succeeded" || completion != "returned" || failed {
        (
            ScriptStatus::Failed,
            Some("script or a required child did not succeed"),
        )
    } else {
        (ScriptStatus::Succeeded, None)
    }
}

/// The classification plus what the audit says went wrong: the script's thrown
/// error or stop reason and each failed child call, bounded for attempt errors.
fn failure_detail(error: &str, script: &Value) -> String {
    let mut causes = Vec::new();
    let completion = script["completion"].as_str().unwrap_or("unknown");
    if completion != "returned" {
        let mut cause = format!("script {completion}");
        if let Some(reason) = script["reason"].as_str() {
            cause.push_str(&format!(" ({reason})"));
        }
        if let Some(message) = script["error"]["message"].as_str() {
            match script["error"]["name"].as_str() {
                Some(name) => cause.push_str(&format!(": {name}: {message}")),
                None => cause.push_str(&format!(": {message}")),
            }
        }
        causes.push(cause);
    }
    for child in script["children"].as_array().into_iter().flatten() {
        let state = child["executionState"].as_str();
        if child["status"] != "failed" && !matches!(state, Some("failed" | "expired" | "cancelled"))
        {
            continue;
        }
        let mut cause = format!(
            "{} {}",
            child["commandId"].as_str().unwrap_or("command"),
            state.unwrap_or_else(|| child["status"].as_str().unwrap_or("failed"))
        );
        if let Some(code) = child["errorCode"].as_str() {
            cause.push_str(&format!(" ({code})"));
        }
        causes.push(cause);
    }
    let detail = format!("{error}: {}", causes.join("; "));
    match detail.char_indices().nth(FAILURE_DETAIL_CHARS) {
        Some((end, _)) => format!("{}…", &detail[..end]),
        None if causes.is_empty() => error.to_owned(),
        None => detail,
    }
}

fn is_validator_stage(stage: &str) -> bool {
    let stage = stage.to_ascii_lowercase();
    stage.contains("validator") || stage == "validate" || stage == "verify" || stage == "__verify"
}

fn script_arguments(source: &str, input: &Value, timeout: Duration) -> Value {
    json!({
        "source": source,
        "input": input,
        "limits": {
            "timeoutMs": u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX).clamp(1, 30 * 60 * 1000),
            "maxCalls": SCRIPT_CALLS_MAX,
            "outputBytes": SCRIPT_OUTPUT_MAX,
        }
    })
}

fn store_error(error: sqlx::Error) -> CommandError {
    tracing::error!(%error, "workflow script binding persistence failed");
    CommandError::new(
        ErrorCode::ExecutionFailed,
        "workflow script persistence is unavailable",
    )
}

async fn cancel_task(
    pool: &SqlitePool,
    processes: &Arc<ProcessService>,
    task_id: &str,
) -> rushdino_common::Result<()> {
    let persisted = persist_cancellation(pool, task_id).await;
    if let Err(error) = &persisted {
        tracing::error!(%error, task_id, "workflow task cancellation could not be persisted");
    }
    processes
        .stop_task(task_id, process::reason::PARENT_ABORT)
        .await;
    persisted.map_err(|error| rushdino_common::AppError::Db(Box::new(error)))
}

/// Classifies and settles a binding in one immediate transaction, so a launch
/// that publishes its receipt concurrently cannot be recorded as cancelled.
/// A `running` binding may have a launch in flight and is therefore unknown.
async fn persist_cancellation(
    pool: &SqlitePool,
    task_id: &str,
) -> std::result::Result<(), sqlx::Error> {
    let now = task::now();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let has_invocation = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM command_invocations i JOIN workflow_script_bindings b \
         ON b.task_id = i.task_id WHERE b.task_id = ? AND i.request_id = b.request_id)",
    )
    .bind(task_id)
    .fetch_one(&mut *tx)
    .await?;
    let binding =
        sqlx::query("SELECT execution_id,state FROM workflow_script_bindings WHERE task_id = ?")
            .bind(task_id)
            .fetch_optional(&mut *tx)
            .await?;
    let execution_id = binding
        .as_ref()
        .and_then(|row| row.get::<Option<String>, _>("execution_id"));
    let launching = binding.as_ref().is_some_and(|row| {
        matches!(
            row.get::<String, _>("state").as_str(),
            "running" | "cancel_requested"
        )
    });
    let uncertain = has_invocation || execution_id.is_some() || launching;
    let status = if uncertain { "unknown" } else { "cancelled" };
    let mut children = Vec::new();
    if let Some(execution_id) = execution_id.as_deref() {
        match sqlx::query(
            "SELECT c.sequence,c.request_id,c.command_id,c.status,c.error_code,c.invocation_id, \
             c.child_execution_id AS execution_id,e.state AS execution_state,c.replayed,c.recovered \
             FROM command_script_calls c LEFT JOIN command_executions e \
             ON e.id = c.child_execution_id WHERE c.execution_id = ? ORDER BY c.sequence",
        )
        .bind(execution_id)
        .fetch_all(&mut *tx)
        .await
        {
            Ok(rows) => {
                children = rows
                    .iter()
                    .map(|row| {
                        json!({
                            "sequence": row.get::<i64,_>("sequence"),
                            "requestId": row.get::<String,_>("request_id"),
                            "commandId": row.get::<String,_>("command_id"),
                            "status": row.get::<String,_>("status"),
                            "errorCode": row.get::<Option<String>,_>("error_code"),
                            "invocationId": row.get::<Option<String>,_>("invocation_id"),
                            "executionId": row.get::<Option<String>,_>("execution_id"),
                            "executionState": row.get::<Option<String>,_>("execution_state"),
                            "replayed": row.get::<bool,_>("replayed"),
                            "recovered": row.get::<Option<String>,_>("recovered"),
                        })
                    })
                    .collect();
            }
            Err(error) => {
                tracing::error!(%error, task_id, "workflow child execution references could not be read");
            }
        }
    }
    let outcome = status_outcome(
        status,
        execution_id.as_deref(),
        Value::Null,
        children,
        Some(if uncertain {
            "workflow execution was cancelled with an unknown effect"
        } else {
            "workflow execution was cancelled before launch"
        }),
    );
    sqlx::query(
        "UPDATE workflow_script_bindings SET state = ?,outcome_json = COALESCE(outcome_json,?),updated_at = ? \
         WHERE task_id = ? AND state IN ('prepared','running','cancel_requested')",
    )
    .bind(status)
    .bind(outcome.to_string())
    .bind(&now)
    .bind(task_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE command_tasks SET state = 'cancelled',version = version + 1,updated_at = ? \
         WHERE id = ? AND state IN ('queued','running','awaiting_agent','verifying','cancel_requested')",
    )
    .bind(&now)
    .bind(task_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE command_task_grants SET revoked_at = COALESCE(revoked_at,?), \
         version = version + 1,updated_at = ? WHERE task_id = ?",
    )
    .bind(&now)
    .bind(&now)
    .bind(task_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

#[async_trait]
impl CommandHandler for CodingAgentRun {
    fn command_id(&self) -> &'static str {
        "coding_agent.run"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn run(
        &self,
        call: &Invocation<'_>,
        arguments: Value,
    ) -> std::result::Result<Value, CommandError> {
        let args: CodingAgentArgs = crate::commands::parse_arguments(arguments)?;
        if !matches!(args.agent.as_str(), "claude-code" | "opencode" | "pi") {
            return Err(CommandError::invalid(
                "agent must be claude-code, opencode or pi; Codex and Antigravity sessions are not implemented",
            ));
        }
        if args.prompt.trim().is_empty() || args.prompt.len() > 32 * 1024 {
            return Err(CommandError::invalid("prompt must be 1-32768 bytes"));
        }
        if args
            .resume_session_id
            .as_deref()
            .is_some_and(|id| id.trim().is_empty() || id.len() > 256)
        {
            return Err(CommandError::invalid(
                "resumeSessionId must contain 1-256 bytes",
            ));
        }
        if args.workspace_id.is_some() == args.environment_id.is_some() {
            return Err(CommandError::invalid(
                "pass exactly one of workspaceId and environmentId",
            ));
        }
        let timeout_secs = args.timeout_secs.unwrap_or(1800);
        if !(1..=1800).contains(&timeout_secs) {
            return Err(CommandError::invalid("timeoutSecs must be 1-1800"));
        }
        let task = call.task.ok_or_else(|| task::task_not_found("none"))?;
        let binding = sqlx::query(
            "SELECT b.work_id,b.attempt_id,b.project_id,b.stage,w.conversation_id \
             FROM workflow_script_bindings b JOIN works w \
             ON w.work_id = b.work_id AND w.owner_id = b.owner_id \
             JOIN workflow_attempts a ON a.attempt_id = b.attempt_id AND a.work_id = b.work_id \
             JOIN work_project_context p ON p.work_id = w.work_id \
             WHERE b.task_id = ? AND b.project_id = ? \
               AND p.project_id = b.project_id AND w.state IN ('executing','waiting_for_input') \
               AND w.reason <> 'deleted' AND a.status = 'running' AND b.state = 'running'",
        )
        .bind(&task.task_id)
        .bind(&task.project_id)
        .fetch_optional(call.tasks.pool())
        .await
        .map_err(|_| {
            CommandError::new(
                ErrorCode::ExecutionFailed,
                "workflow coding binding lookup failed",
            )
        })?
        .ok_or_else(|| {
            CommandError::new(
                ErrorCode::CapabilityDenied,
                "coding_agent.run requires a live workflow script binding",
            )
        })?;
        let workflow_id: String = binding.get("work_id");
        let attempt_id: String = binding.get("attempt_id");
        let stage: String = binding.get("stage");
        let conversation_id: Option<String> = binding.get("conversation_id");
        if is_validator_stage(&stage) {
            return Err(CommandError::new(
                ErrorCode::CapabilityDenied,
                "coding-agent sessions are not granted to validation stages",
            ));
        }
        if call.runtime.kill_switch.engaged() {
            return Err(CommandError::new(
                ErrorCode::Halted,
                "the kill switch is engaged",
            ));
        }
        let service = call.processes.service().ok_or_else(|| {
            CommandError::new(
                ErrorCode::ExecutionFailed,
                "workflow command service is unavailable",
            )
        })?;
        let broker = service.workflow_broker.get().ok_or_else(|| {
            CommandError::new(
                ErrorCode::CommandUnavailable,
                "workflow coding-agent broker is unavailable",
            )
        })?;
        let (_, mut cancellation) = service.workflow_cancellation_channel(&task.task_id);
        let (cwd, env) = match (&args.workspace_id, &args.environment_id) {
            (Some(workspace), _) => {
                let (_workspace, cwd, _) = call
                    .processes
                    .resolve(task, workspace, args.cwd.as_deref())
                    .await?;
                (cwd, Vec::new())
            }
            (None, Some(id)) => environment_cwd(call, id, args.cwd.as_deref()).await?,
            (None, None) => unreachable!("one of them was required above"),
        };
        let permission = Arc::new(WorkflowPermission {
            cwd: cwd.clone(),
            sandboxed: rushdino_agent::seatbelt::available(),
        });
        let coding_task = CodingAgentTask {
            agent: args.agent.clone(),
            prompt: args.prompt,
            cwd,
            resume_session_id: args.resume_session_id,
            timeout_secs,
            session_id: Some(format!("workflow-{attempt_id}")),
            conversation_id,
            run_id: Some(task.run_id.clone()),
            permission: Some(permission),
            events: None,
            env,
        };
        let run = broker.run_workflow_coding_agent(coding_task, workflow_id, attempt_id);
        let outcome = tokio::select! {
            result = run => result.map_err(|error| {
                CommandError::new(ErrorCode::ExecutionFailed, error.to_string())
            })?,
            changed = cancellation.changed() => {
                let _ = changed;
                return Err(CommandError::new(ErrorCode::ExecutionFailed, "workflow coding-agent session was cancelled"));
            }
        };
        if outcome.is_error {
            return Err(CommandError::new(
                ErrorCode::ExecutionFailed,
                "coding-agent session failed",
            )
            .with_details(json!({
                "agent": args.agent,
                "sessionId": outcome.agent_session_id,
                "result": outcome.result,
                "activity": outcome.activity,
            })));
        }
        Ok(json!({
            "agent": args.agent,
            "sessionId": outcome.agent_session_id,
            "status": "succeeded",
            "result": outcome.result,
            "activity": outcome.activity,
        }))
    }
}

/// The working directory and `RUSHDINO_ENV_*` variables of a session in a ready environment
/// of the calling stage's Workflow or Task; `cwd` is relative to its worktree.
async fn environment_cwd(
    call: &Invocation<'_>,
    id: &str,
    cwd: Option<&str>,
) -> std::result::Result<(PathBuf, Vec<(String, String)>), CommandError> {
    let stage = super::environment::stage(call).await?;
    let environments = super::environment::environments(call)?;
    let record = super::environment::usable(call, &environments, &stage, id).await?;
    if record.state != crate::environments::EnvironmentState::Ready {
        return Err(CommandError::new(
            ErrorCode::TaskInactive,
            format!(
                "environment {id} is {}; start it before a session",
                record.state.as_str()
            ),
        ));
    }
    let root = record
        .worktree
        .canonicalize()
        .map_err(|error| CommandError::new(ErrorCode::ExecutionFailed, error.to_string()))?;
    let dir = match cwd {
        None => root.clone(),
        Some(relative) => {
            let relative = Path::new(relative);
            if relative.is_absolute()
                || relative
                    .components()
                    .any(|part| !matches!(part, Component::Normal(_)))
            {
                return Err(CommandError::new(
                    ErrorCode::PathDenied,
                    "cwd must be a relative path inside the environment",
                ));
            }
            root.join(relative).canonicalize().map_err(|error| {
                CommandError::invalid(format!("cwd is not a directory: {error}"))
            })?
        }
    };
    if !dir.starts_with(&root) || !dir.is_dir() {
        return Err(CommandError::new(
            ErrorCode::PathDenied,
            "cwd must stay inside the environment",
        ));
    }
    let vars = environments
        .session_vars(&record)
        .await
        .map_err(|error| CommandError::new(ErrorCode::ExecutionFailed, error.to_string()))?;
    Ok((dir, vars))
}

struct WorkflowPermission {
    cwd: PathBuf,
    sandboxed: bool,
}

impl WorkflowPermission {
    fn path_allowed(&self, value: Option<&str>) -> bool {
        let Some(value) = value else {
            return false;
        };
        let path = Path::new(value);
        if path
            .components()
            .any(|component| matches!(component, Component::ParentDir))
        {
            return false;
        }
        if path.is_absolute() && !path.starts_with(&self.cwd) {
            return false;
        }
        let mut probe = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.cwd.join(path)
        };
        loop {
            if let Ok(canonical) = std::fs::canonicalize(&probe) {
                return canonical.starts_with(&self.cwd);
            }
            if !probe.pop() {
                return false;
            }
        }
    }
}

#[async_trait]
impl ToolPermission for WorkflowPermission {
    async fn decide(&self, tool: &str, input: &Value) -> std::result::Result<(), String> {
        match tool {
            "Bash" | "bash" => {
                let command = input["command"].as_str().unwrap_or_default();
                if dangerous(command).is_some() {
                    return Err("command is blocked by the workflow coding-agent policy".to_owned());
                }
                if !self.sandboxed {
                    return Err("shell commands require the coding-agent process sandbox; use exec.process for project checks".to_owned());
                }
                Ok(())
            }
            "Read" | "read" => self
                .path_allowed(input["file_path"].as_str().or(input["path"].as_str()))
                .then_some(())
                .ok_or_else(|| "file access must stay inside the workflow Project".to_owned()),
            "Edit" | "edit" | "Write" | "write" => self
                .path_allowed(input["file_path"].as_str().or(input["path"].as_str()))
                .then_some(())
                .ok_or_else(|| "file edits must stay inside the workflow Project".to_owned()),
            "Glob" | "Grep" | "grep" | "find" | "ls" => self
                .path_allowed(input["path"].as_str())
                .then_some(())
                .ok_or_else(|| "searches must stay inside the workflow Project".to_owned()),
            _ => Err(format!(
                "tool {tool} is unavailable to workflow coding sessions"
            )),
        }
    }
}

/// A running attempt stays live while its Workflow is paused: pause only stops
/// new nodes from being dispatched.
fn attempt_live(workflow_state: &str) -> bool {
    matches!(workflow_state, "executing" | "waiting_for_input")
}

#[cfg(test)]
#[path = "workflow_tests.rs"]
mod tests;
