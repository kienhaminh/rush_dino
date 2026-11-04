//! Workflow operations the HTTP routes map to: listing, reading, creating, deleting and
//! commanding durable Workflows and their templates, for the operator or for the agent a CLI
//! call comes from. An agent working in a Project reaches only that Project's Workflows, a
//! delegated agent controls none, and only the operator reconciles (ADR 0006, 0053).
use rushdino_agent::caller::{self, Caller};
use rushdino_common::{orchestration::WorkflowGraph, AppError};
use serde_json::{json, Value};

use super::{
    workflow_store::{
        graph::{GraphAction, GraphCommand},
        StoreError,
    },
    workflow_templates::WorkflowTemplateScope,
    OrchestrationService,
};

/// How a refused operation is reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    Invalid,
    Conflict,
    NotFound,
    Unavailable,
}

/// A failed Workflow operation: a store refusal with its code, a coded refusal, or an
/// application error.
#[derive(Debug)]
pub(crate) enum OperationError {
    Store(StoreError),
    Refused {
        kind: Refusal,
        code: &'static str,
        message: &'static str,
    },
    App(AppError),
}

impl From<StoreError> for OperationError {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

impl From<AppError> for OperationError {
    fn from(error: AppError) -> Self {
        Self::App(error)
    }
}

impl From<sqlx::Error> for OperationError {
    fn from(error: sqlx::Error) -> Self {
        Self::App(error.into())
    }
}

type OperationResult<T> = std::result::Result<T, OperationError>;

fn refused(kind: Refusal, code: &'static str, message: &'static str) -> OperationError {
    OperationError::Refused {
        kind,
        code,
        message,
    }
}

fn valid_command_id(id: &str) -> bool {
    !id.trim().is_empty() && id.len() <= 128
}

/// A new Workflow as its creator sends it.
pub(crate) struct NewWorkflow {
    pub(crate) command_id: String,
    pub(crate) expected_version: u64,
    pub(crate) project_id: String,
    pub(crate) graph: WorkflowGraph,
}

impl OrchestrationService {
    fn ensure_dispatcher(&self) -> OperationResult<()> {
        if self.graph_ownership.is_none() {
            return Err(refused(
                Refusal::Conflict,
                "dispatcher_owned_elsewhere",
                "Workflow dispatcher is owned by another server.",
            ));
        }
        Ok(())
    }

    /// The Project a Workflow belongs to, if any.
    async fn workflow_project(&self, owner: &str, work: &str) -> OperationResult<Option<String>> {
        Ok(sqlx::query_scalar(
            "SELECT p.project_id FROM work_project_context p \
             JOIN works w ON w.work_id=p.work_id WHERE p.work_id=? AND w.owner_id=? AND w.reason <> 'deleted'",
        )
        .bind(work)
        .bind(owner)
        .fetch_optional(self.store.pool())
        .await?
        .flatten())
    }

    /// A Workflow outside the calling agent's Project is not found.
    async fn ensure_sees_workflow(
        &self,
        owner: &str,
        caller: Option<&Caller>,
        work: &str,
    ) -> OperationResult<()> {
        if caller
            .and_then(|caller| caller.project.as_deref())
            .is_none()
        {
            return Ok(());
        }
        let project = self.workflow_project(owner, work).await?;
        if project.is_none() || !caller::sees(caller, project.as_deref()) {
            return Err(StoreError::NotFound.into());
        }
        Ok(())
    }

    pub(crate) async fn workflow_list(
        &self,
        owner: &str,
        caller: Option<&Caller>,
        project: Option<&str>,
        agent: Option<&str>,
    ) -> OperationResult<Value> {
        let project = caller::bind_project(caller, project)?;
        Ok(self
            .store
            .graph_list_filtered(owner, None, project.as_deref(), agent)
            .await?)
    }

    /// A Workflow with each attempt's script executions and the Epoch its run was admitted with.
    pub(crate) async fn workflow_get(
        &self,
        owner: &str,
        caller: Option<&Caller>,
        work: &str,
    ) -> OperationResult<Value> {
        self.ensure_sees_workflow(owner, caller, work).await?;
        let mut detail = self.store.graph_get(owner, work).await?;
        let bindings = sqlx::query_as::<_, (String, String, Option<String>, String, String)>(
            "SELECT attempt_id,stage,execution_id,state,task_id FROM workflow_script_bindings \
             WHERE owner_id=? AND work_id=? ORDER BY created_at",
        )
        .bind(owner)
        .bind(work)
        .fetch_all(self.store.pool())
        .await?;
        if let Some(attempts) = detail["attempts"].as_array_mut() {
            for attempt in attempts {
                let refs: Vec<_> = bindings
                    .iter()
                    .filter(|b| attempt["attemptId"] == b.0 || attempt["id"] == b.0)
                    .map(|b| json!({"stage":b.1,"executionId":b.2,"state":b.3,"commandTaskId":b.4}))
                    .collect();
                attempt["scriptExecutions"] = json!(refs);
            }
        }
        if let Some(engine) = self.engine() {
            detail["epochId"] = json!(engine.workflow_run_epoch_id(work).await?);
        }
        Ok(detail)
    }

    /// A Workflow's nodes with their latest state.
    pub(crate) async fn workflow_nodes(
        &self,
        owner: &str,
        caller: Option<&Caller>,
        work: &str,
    ) -> OperationResult<Value> {
        self.ensure_sees_workflow(owner, caller, work).await?;
        Ok(self.store.graph_nodes(owner, work).await?)
    }

    /// One node's attempts, newest first, 20 unless `limit` says otherwise.
    pub(crate) async fn workflow_node_attempts(
        &self,
        owner: &str,
        caller: Option<&Caller>,
        work: &str,
        node: &str,
        limit: Option<u64>,
    ) -> OperationResult<Value> {
        if node.trim().is_empty() {
            return Err(AppError::Validation("nodeId required".into()).into());
        }
        self.ensure_sees_workflow(owner, caller, work).await?;
        Ok(self
            .store
            .graph_node_attempts(owner, work, node, limit.unwrap_or(20))
            .await?)
    }

    /// A Workflow's events after `cursor`, 50 unless `limit` says otherwise.
    pub(crate) async fn workflow_events(
        &self,
        owner: &str,
        caller: Option<&Caller>,
        work: &str,
        cursor: Option<u64>,
        limit: Option<u64>,
    ) -> OperationResult<Value> {
        self.ensure_sees_workflow(owner, caller, work).await?;
        Ok(self
            .store
            .graph_events(owner, work, cursor.unwrap_or(0), limit.unwrap_or(50))
            .await?)
    }

    /// Replays an existing creation receipt; new executions must belong to a Task.
    pub(crate) async fn workflow_create(
        &self,
        owner: &str,
        caller: Option<&Caller>,
        request: NewWorkflow,
    ) -> OperationResult<Value> {
        caller::may_control(caller, "Workflows")?;
        if !valid_command_id(&request.command_id) {
            return Err(refused(
                Refusal::Invalid,
                "invalid_command_id",
                "commandId must contain 1 to 128 bytes.",
            ));
        }
        self.ensure_dispatcher()?;
        let project =
            caller::bind_project(caller, Some(&request.project_id))?.unwrap_or(request.project_id);
        let digest = rushdino_common::orchestration::command_digest(
            "operator_workflow",
            &(owner, &request.command_id),
        )
        .map_err(|_| {
            refused(
                Refusal::Invalid,
                "invalid_command_id",
                "Invalid command identity.",
            )
        })?;
        let work = format!("work_{}", &digest[..32]);
        let has_receipt: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM work_command_receipts r \
             JOIN works w ON w.owner_id=r.owner_id AND w.work_id=r.work_id \
             WHERE r.owner_id=? AND r.work_id=? AND r.command_id=? AND w.reason <> 'deleted')",
        )
        .bind(owner)
        .bind(&work)
        .bind(&request.command_id)
        .fetch_one(self.store.pool())
        .await?;
        if !has_receipt {
            return Err(refused(
                Refusal::Invalid,
                "task_required",
                "Create or start a Task and select a Workflow.",
            ));
        }
        let conversation = self.desktop_conversation().await?;
        let command = GraphCommand {
            action: GraphAction::Create,
            command_id: request.command_id,
            expected_version: request.expected_version,
            graph: Some(request.graph),
            reason: None,
        };
        Ok(self
            .create_project_graph(
                &work,
                &command,
                &conversation,
                caller.and_then(|caller| caller.run.as_deref()),
                &project,
                caller.map(|caller| caller.actor.as_str()),
            )
            .await?)
    }

    pub(crate) async fn workflow_delete(
        &self,
        owner: &str,
        caller: Option<&Caller>,
        work: &str,
        expected_version: u64,
    ) -> OperationResult<()> {
        caller::may_control(caller, "Workflows")?;
        self.ensure_sees_workflow(owner, caller, work).await?;
        self.ensure_dispatcher()?;
        Ok(self
            .store
            .graph_delete(owner, work, expected_version)
            .await?)
    }

    /// Starts, pauses, resumes, cancels, retries, revises or reconciles a Workflow. Pause reasons
    /// are the system's; a revision is admitted against its Project's Specs and cannot change its
    /// Project; cancelling stops its scripts.
    pub(crate) async fn workflow_command(
        &self,
        owner: &str,
        caller: Option<&Caller>,
        work: &str,
        command: &GraphCommand,
    ) -> OperationResult<Value> {
        caller::may_control(caller, "Workflows")?;
        if matches!(
            command.action,
            GraphAction::Start | GraphAction::Resume | GraphAction::Retry | GraphAction::Revise
        ) {
            if let Some(caller) = caller {
                caller.permission_policy.ensure_supported()?;
            }
        }
        if command.action == GraphAction::Create {
            return Err(refused(
                Refusal::Invalid,
                "create_through_chat",
                "Create or start a Task and select a Workflow.",
            ));
        }
        if command.reason.is_some() {
            return Err(refused(
                Refusal::Invalid,
                "system_pause_reason",
                "Pause reasons other than paused are set by the system.",
            ));
        }
        if command.action == GraphAction::Reconcile && caller.is_some() {
            return Err(refused(
                Refusal::Invalid,
                "operator_reconciles",
                "Reconciliation requires the operator control screen.",
            ));
        }
        self.ensure_sees_workflow(owner, caller, work).await?;
        self.ensure_dispatcher()?;
        if command.action == GraphAction::Start {
            let standalone_without_receipt: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM works w WHERE w.owner_id=? AND w.work_id=? \
                 AND w.reason <> 'deleted' \
                 AND NOT EXISTS(SELECT 1 FROM task_phases p LEFT JOIN task_script_batches b \
                     ON b.phase_id=p.phase_id WHERE p.owner_id=w.owner_id \
                     AND (p.workflow_id=w.work_id OR b.workflow_id=w.work_id)) \
                 AND NOT EXISTS(SELECT 1 FROM work_command_receipts r WHERE r.owner_id=w.owner_id \
                     AND r.work_id=w.work_id AND r.command_id=?))",
            )
            .bind(owner)
            .bind(work)
            .bind(&command.command_id)
            .fetch_one(self.store.pool())
            .await?;
            if standalone_without_receipt {
                return Err(refused(
                    Refusal::Invalid,
                    "task_required",
                    "Create or start a Task and select a Workflow.",
                ));
            }
        }
        if command.action == GraphAction::Revise {
            if let Some(graph) = command.graph.as_ref() {
                self.admit_revision(owner, work, graph).await?;
            }
        }
        let epoch = self.admission_epoch(command.action, work).await?;
        let result = self
            .store
            .graph_command(owner, work, command, None, epoch.as_deref())
            .await?;
        if command.action == GraphAction::Cancel {
            if let Some(commands) = self.commands.get() {
                commands.cancel_workflow_scripts(work).await?;
            }
        }
        Ok(result)
    }

    async fn admit_revision(
        &self,
        owner: &str,
        work: &str,
        graph: &WorkflowGraph,
    ) -> OperationResult<()> {
        self.validate_graph_agents(graph)?;
        if let Some(project) = self.workflow_project(owner, work).await? {
            super::workflow_specs::admit_for_project(&self.specs(), &project, graph).await?;
            return Ok(());
        }
        let conversation: Option<String> = sqlx::query_scalar(
            "SELECT conversation_id FROM works WHERE work_id=? AND owner_id=? AND reason <> 'deleted'",
        )
        .bind(work)
        .bind(owner)
        .fetch_optional(self.store.pool())
        .await?
        .flatten();
        if let Some(conversation) = conversation {
            let inferred = super::workflow_specs::admit(
                self.store.pool(),
                &self.specs(),
                &conversation,
                graph,
            )
            .await?;
            if !graph.specs.is_empty() && inferred.is_some() {
                return Err(AppError::Validation(
                    "revising a Workflow cannot change its Project binding".into(),
                )
                .into());
            }
        }
        Ok(())
    }

    /// The scope templates live in: a Project (the calling agent's own, or an existing one the
    /// operator names) or the operator's.
    async fn template_scope(
        &self,
        caller: Option<&Caller>,
        project_id: Option<&str>,
    ) -> OperationResult<WorkflowTemplateScope> {
        if project_id.is_some_and(|project| project.trim().is_empty()) {
            return Err(refused(
                Refusal::Invalid,
                "invalid_project_id",
                "projectId must be a non-empty Project ID.",
            ));
        }
        let Some(project_id) = caller::bind_project(caller, project_id)? else {
            return Ok(WorkflowTemplateScope::Operator);
        };
        if !crate::project_store::project_exists(self.store.pool(), &project_id).await? {
            return Err(refused(
                Refusal::NotFound,
                "project_not_found",
                "The requested Project does not exist.",
            ));
        }
        Ok(WorkflowTemplateScope::Project { project_id })
    }

    pub(crate) async fn workflow_templates(
        &self,
        caller: Option<&Caller>,
        project_id: Option<&str>,
    ) -> OperationResult<Value> {
        let scope = self.template_scope(caller, project_id).await?;
        self.desktop_conversation().await?;
        Ok(self
            .workflow_template_action(scope, json!({"action": "template_list"}))
            .await?)
    }

    /// Saves, reads or runs a template; `args` holds the action and its arguments.
    pub(crate) async fn workflow_template_command(
        &self,
        caller: Option<&Caller>,
        command_id: &str,
        project_id: Option<&str>,
        args: Value,
    ) -> OperationResult<Value> {
        if !valid_command_id(command_id) {
            return Err(refused(
                Refusal::Invalid,
                "invalid_command_id",
                "commandId must be a non-empty string of at most 128 bytes.",
            ));
        }
        let scope = self.template_scope(caller, project_id).await?;
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !matches!(
            action,
            "template_save" | "template_list" | "template_get" | "template_run"
        ) {
            return Err(refused(
                Refusal::Invalid,
                "invalid_template_action",
                "Only template actions are accepted at this endpoint.",
            ));
        }
        self.desktop_conversation().await?;
        Ok(self.workflow_template_action(scope, args).await?)
    }

    /// The desktop conversation operator-created Workflows belong to.
    async fn desktop_conversation(&self) -> OperationResult<String> {
        if let Some(engine) = self.engine() {
            return Ok(engine.ensure_app_conversations().await?.id);
        }
        let id = rushdino_common::models::DESKTOP_CONVERSATION_ID;
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM conversations WHERE id=?)")
                .bind(id)
                .fetch_one(self.store.pool())
                .await?;
        if exists {
            Ok(id.to_owned())
        } else {
            Err(refused(
                Refusal::Unavailable,
                "runtime_unavailable",
                "The desktop conversation is unavailable.",
            ))
        }
    }

    fn engine(&self) -> Option<std::sync::Arc<rushdino_agent::AgentEngine>> {
        self.runtime
            .get()
            .and_then(std::sync::Weak::upgrade)
            .and_then(|runtime| runtime.engine_opt())
    }
}

#[cfg(test)]
#[path = "workflow_operations_tests.rs"]
mod tests;
