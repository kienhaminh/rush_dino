//! `environment.*` commands: a Workflow script creates, reads, probes and releases the runnable
//! environments of its Workflow or Task, the same ones v3 `environment.*` functions use.
use async_trait::async_trait;
use rushdino_common::{
    commands::{CommandError, ErrorCode},
    AppError,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;

use super::{task, CommandHandler, Invocation};
use crate::{
    environments::EnvironmentService,
    orchestration::workflow_environment_functions::{self as functions, Caller},
};

pub(crate) struct Create;
pub(crate) struct Get;
pub(crate) struct Probe;
pub(crate) struct Release;

/// The live Workflow script stage the calling task runs.
pub(super) struct Stage {
    pub workflow_id: String,
    pub node_id: String,
    pub project_id: String,
}

impl Stage {
    pub(super) fn caller(&self) -> Caller<'_> {
        Caller {
            workflow_id: &self.workflow_id,
            node_id: &self.node_id,
            project: Some(&self.project_id),
        }
    }
}

/// The running Workflow stage bound to the calling task.
pub(super) async fn stage(call: &Invocation<'_>) -> Result<Stage, CommandError> {
    let task = call.task.ok_or_else(|| task::task_not_found("none"))?;
    let row = sqlx::query(
        "SELECT b.work_id, a.node_id, b.project_id FROM workflow_script_bindings b \
         JOIN works w ON w.work_id = b.work_id AND w.owner_id = b.owner_id \
         JOIN workflow_attempts a ON a.attempt_id = b.attempt_id AND a.work_id = b.work_id \
         JOIN work_project_context p ON p.work_id = w.work_id \
         WHERE b.task_id = ? AND b.project_id = ? AND p.project_id = b.project_id \
           AND w.state IN ('executing','waiting_for_input') AND w.reason <> 'deleted' \
           AND a.status = 'running' AND b.state = 'running'",
    )
    .bind(&task.task_id)
    .bind(&task.project_id)
    .fetch_optional(call.tasks.pool())
    .await
    .map_err(|_| CommandError::new(ErrorCode::ExecutionFailed, "workflow binding lookup failed"))?
    .ok_or_else(|| {
        CommandError::new(
            ErrorCode::CapabilityDenied,
            "environment commands require a live workflow script binding",
        )
    })?;
    Ok(Stage {
        workflow_id: row.get("work_id"),
        node_id: row.get("node_id"),
        project_id: row.get("project_id"),
    })
}

pub(super) fn environments(
    call: &Invocation<'_>,
) -> Result<std::sync::Arc<EnvironmentService>, CommandError> {
    call.processes
        .service()
        .and_then(|service| service.environments.get().cloned())
        .ok_or_else(|| {
            CommandError::new(
                ErrorCode::CommandUnavailable,
                "runnable environments are unavailable",
            )
        })
}

/// The environment the stage may use, or `not_found` without saying whether another
/// Workflow owns it.
pub(super) async fn usable(
    call: &Invocation<'_>,
    environments: &EnvironmentService,
    stage: &Stage,
    id: &str,
) -> Result<crate::environments::EnvironmentRecord, CommandError> {
    functions::usable(environments, call.tasks.pool(), &stage.caller(), id)
        .await
        .map_err(failure)?
        .ok_or_else(|| {
            CommandError::new(
                ErrorCode::NotFound,
                format!("no environment {id} belongs to this Workflow or Task"),
            )
        })
}

pub(super) fn failure(error: AppError) -> CommandError {
    match error {
        AppError::Validation(message) => CommandError::invalid(message),
        AppError::NotFound(message) => CommandError::new(ErrorCode::NotFound, message),
        AppError::Conflict(message) => CommandError::new(ErrorCode::TaskActive, message),
        other => CommandError::new(ErrorCode::ExecutionFailed, other.to_string()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CreateArgs {
    folder_id: Option<String>,
    base: Option<String>,
    proxy: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IdArgs {
    environment_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProbeArgs {
    environment_id: String,
    path: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReleaseArgs {
    environment_id: String,
    ttl_hours: Option<u64>,
    /// The pull request opened from the environment's branch, recorded on it.
    pr_url: Option<String>,
}

/// Runs a v3 `environment.*` function for the stage; the functions own the checks.
async fn function(call: &Invocation<'_>, name: &str, input: Value) -> Result<Value, CommandError> {
    let stage = stage(call).await?;
    let environments = environments(call)?;
    if call.runtime.kill_switch.engaged() {
        return Err(CommandError::new(
            ErrorCode::Halted,
            "the kill switch is engaged",
        ));
    }
    functions::execute(
        Some(&environments),
        call.tasks.pool(),
        &stage.caller(),
        name,
        &input,
    )
    .await
    .map_err(failure)
}

#[async_trait]
impl CommandHandler for Create {
    fn command_id(&self) -> &'static str {
        "environment.create"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn run(
        &self,
        call: &Invocation<'_>,
        arguments: Value,
    ) -> std::result::Result<Value, CommandError> {
        let args: CreateArgs = super::parse_arguments(arguments)?;
        function(
            call,
            "environment.create",
            json!({"folderId": args.folder_id, "base": args.base, "proxy": args.proxy}),
        )
        .await
    }
}

#[async_trait]
impl CommandHandler for Get {
    fn command_id(&self) -> &'static str {
        "environment.get"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn run(
        &self,
        call: &Invocation<'_>,
        arguments: Value,
    ) -> std::result::Result<Value, CommandError> {
        let args: IdArgs = super::parse_arguments(arguments)?;
        let stage = stage(call).await?;
        let environments = environments(call)?;
        let record = usable(call, &environments, &stage, &args.environment_id).await?;
        Ok(functions::summary(&environments, &record))
    }
}

#[async_trait]
impl CommandHandler for Probe {
    fn command_id(&self) -> &'static str {
        "environment.probe"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn run(
        &self,
        call: &Invocation<'_>,
        arguments: Value,
    ) -> std::result::Result<Value, CommandError> {
        let args: ProbeArgs = super::parse_arguments(arguments)?;
        let stage = stage(call).await?;
        let environments = environments(call)?;
        usable(call, &environments, &stage, &args.environment_id).await?;
        functions::execute(
            Some(&environments),
            call.tasks.pool(),
            &stage.caller(),
            "environment.probe",
            &json!({"environment": {"id": args.environment_id}, "path": args.path}),
        )
        .await
        .map_err(failure)
    }
}

#[async_trait]
impl CommandHandler for Release {
    fn command_id(&self) -> &'static str {
        "environment.release"
    }

    fn contract_version(&self) -> u32 {
        1
    }

    async fn run(
        &self,
        call: &Invocation<'_>,
        arguments: Value,
    ) -> std::result::Result<Value, CommandError> {
        let args: ReleaseArgs = super::parse_arguments(arguments)?;
        let stage = stage(call).await?;
        let environments = environments(call)?;
        usable(call, &environments, &stage, &args.environment_id).await?;
        let mut input = json!({"environment": {"id": args.environment_id}});
        if let Some(hours) = args.ttl_hours {
            input["ttlHours"] = hours.into();
        }
        if let Some(url) = args.pr_url {
            input["prUrl"] = url.into();
        }
        function(call, "environment.release", input).await
    }
}
