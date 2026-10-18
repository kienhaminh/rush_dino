//! `environment.*` Workflow functions and the environment an agent session works in. A
//! Workflow node creates an environment for its Project, owned by its Workflow and Task phase;
//! later nodes of that Workflow, or of the same Task, probe, release or work in it.
use std::{path::PathBuf, time::Duration};

use rushdino_common::{AppError, Result};
use serde_json::{json, Value};
use sqlx::SqlitePool;

use crate::environments::{
    CreateRequest, EnvironmentRecord, EnvironmentService, EnvironmentState, Owner, ProxyRequest,
};

pub(super) const FUNCTIONS: [&str; 3] = [
    "environment.create",
    "environment.probe",
    "environment.release",
];

/// How long a released environment is kept when the node does not say.
const DEFAULT_TTL_HOURS: u64 = 72;
const MAX_TTL_HOURS: u64 = 24 * 30;

pub(super) fn is_environment_function(function: &str) -> bool {
    FUNCTIONS.contains(&function)
}

/// The Workflow node a function runs for.
pub(crate) struct Caller<'a> {
    pub workflow_id: &'a str,
    pub node_id: &'a str,
    pub project: Option<&'a str>,
}

pub(crate) async fn execute(
    environments: Option<&EnvironmentService>,
    pool: &SqlitePool,
    caller: &Caller<'_>,
    function: &str,
    input: &Value,
) -> Result<Value> {
    let environments =
        environments.ok_or_else(|| AppError::Validation("environments are unavailable".into()))?;
    let project = caller
        .project
        .ok_or_else(|| AppError::Validation("function_requires_project".into()))?;
    match function {
        "environment.create" => {
            let (task_id, phase_id) = task_phase(pool, caller.workflow_id).await?.unzip();
            let proxy = text(input, "proxy")?.map(ProxyRequest::parse).transpose()?;
            let record = environments
                .create(CreateRequest {
                    project_id: project.to_owned(),
                    folder_id: text(input, "folderId")?.map(str::to_owned),
                    base: text(input, "base")?.map(str::to_owned),
                    proxy,
                    owner: Owner {
                        task_id,
                        phase_id,
                        workflow_id: Some(caller.workflow_id.to_owned()),
                        node_id: Some(caller.node_id.to_owned()),
                    },
                })
                .await?;
            Ok(summary(environments, &record))
        }
        "environment.probe" => {
            let record = owned(environments, pool, caller, input).await?;
            let path = text(input, "path")?.unwrap_or("/");
            let probe = environments.probe(&record.id, path).await?;
            Ok(json!({
                "environmentId": record.id,
                "status": probe.status,
                "body": probe.body,
                "truncated": probe.truncated,
                "candidateCommit": probe.candidate_commit,
                "headCommit": probe.head_commit,
                "stale": probe.stale,
            }))
        }
        "environment.release" => {
            let record = owned(environments, pool, caller, input).await?;
            let hours = match input.get("ttlHours") {
                None => DEFAULT_TTL_HOURS,
                Some(value) => value
                    .as_u64()
                    .filter(|hours| (1..=MAX_TTL_HOURS).contains(hours))
                    .ok_or_else(|| {
                        AppError::Validation(format!(
                            "ttlHours must be an integer from 1 to {MAX_TTL_HOURS}"
                        ))
                    })?,
            };
            if let Some(url) = text(input, "prUrl")? {
                environments.record_pr(&record.id, url).await?;
            }
            let record = environments
                .release(&record.id, Duration::from_secs(hours * 3600))
                .await?;
            Ok(json!({
                "id": record.id,
                "state": record.state.as_str(),
                "expiresAt": record.expires_at,
            }))
        }
        _ => Err(AppError::Validation("function_unknown".into())),
    }
}

/// The worktree an agent session works in when its input names an environment
/// (`environment.id`): one of its Workflow or Task, ready, in the bound Project.
pub(super) async fn session_workspace(
    environments: Option<&EnvironmentService>,
    pool: &SqlitePool,
    caller: &Caller<'_>,
    input: &Value,
) -> Result<Option<PathBuf>> {
    if input.get("environment").is_none() {
        return Ok(None);
    }
    let environments =
        environments.ok_or_else(|| AppError::Validation("environments are unavailable".into()))?;
    let record = owned(environments, pool, caller, input).await?;
    if record.state != EnvironmentState::Ready {
        return Err(AppError::Validation(format!(
            "environment {} is {}; a session works only in a ready environment",
            record.id,
            record.state.as_str()
        )));
    }
    Ok(Some(record.worktree))
}

/// The compact output of `environment.create`, which later nodes take through edges.
pub(crate) fn summary(environments: &EnvironmentService, record: &EnvironmentRecord) -> Value {
    let view = environments.view(record);
    json!({
        "id": record.id,
        "state": record.state.as_str(),
        "url": view["url"],
        "directUrl": view["direct_url"],
        "worktree": record.worktree,
        "branch": record.branch,
        "baseCommit": record.base_commit,
        "candidateCommit": record.candidate_commit,
    })
}

/// The environment `input.environment.id` names, if the caller may use it.
async fn owned(
    environments: &EnvironmentService,
    pool: &SqlitePool,
    caller: &Caller<'_>,
    input: &Value,
) -> Result<EnvironmentRecord> {
    let id = input["environment"]["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| AppError::Validation("input requires environment.id".into()))?;
    usable(environments, pool, caller, id)
        .await?
        .ok_or_else(|| {
            AppError::Validation(format!("environment {id} belongs to another Workflow"))
        })
}

/// Environment `id`, when it is in the caller's Project and its Workflow or Task created it;
/// `None` for one the caller may not use, or that does not exist.
pub(crate) async fn usable(
    environments: &EnvironmentService,
    pool: &SqlitePool,
    caller: &Caller<'_>,
    id: &str,
) -> Result<Option<EnvironmentRecord>> {
    let Ok(record) = environments.get(id).await else {
        return Ok(None);
    };
    if caller.project != Some(record.project_id.as_str()) {
        return Ok(None);
    }
    if record.owner.workflow_id.as_deref() == Some(caller.workflow_id) {
        return Ok(Some(record));
    }
    let task = task_phase(pool, caller.workflow_id)
        .await?
        .map(|(task, _)| task);
    Ok(match (&record.owner.task_id, task) {
        (Some(owner), Some(task)) if *owner == task => Some(record),
        _ => None,
    })
}

/// The Task and phase a Workflow runs for, if it runs for one.
async fn task_phase(pool: &SqlitePool, workflow_id: &str) -> Result<Option<(String, String)>> {
    Ok(
        sqlx::query_as("SELECT task_id, phase_id FROM task_phases WHERE workflow_id = ?")
            .bind(workflow_id)
            .fetch_optional(pool)
            .await?,
    )
}

fn text<'a>(input: &'a Value, key: &str) -> Result<Option<&'a str>> {
    match input.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if !value.is_empty() => Ok(Some(value)),
        Some(_) => Err(AppError::Validation(format!(
            "{key} must be a non-empty string"
        ))),
    }
}
