//! Durable user requests executed through bounded, versioned Workflows.
use super::{
    process::ProcessDefinition, AuthenticatedOperator, OrchestrationService, PilotApiError,
};
use crate::state::AppState;
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    Extension, Json,
};
use rushdino_agent::caller::{self, Caller};
use rushdino_common::{orchestration::command_digest, AppError, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Row, Sqlite, Transaction};

pub(super) const MAX_TASK_PHASES: usize = 8;
const MAX_TASK_CRITERIA: usize = 32;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TaskInput {
    pub(crate) command_id: String,
    pub(crate) expected_version: u64,
    pub(crate) title: String,
    pub(crate) request: String,
    pub(crate) criteria: Vec<String>,
    pub(crate) project_id: String,
    pub(crate) preferred_process_id: Option<String>,
    #[serde(default = "auto_selection")]
    pub(crate) workflow_selection: String,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TaskPatch {
    pub(crate) command_id: String,
    pub(crate) expected_version: u64,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) title: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) request: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) criteria: Option<Vec<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) project_id: Option<String>,
    // None retains the Workflow; Some(None) explicitly clears it.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) preferred_process_id: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) workflow_selection: Option<String>,
}

fn present<'de, D, T>(deserializer: D) -> std::result::Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TaskDeleteCommand {
    pub(crate) command_id: String,
    pub(crate) expected_version: u64,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TaskCommand {
    pub(crate) command_id: String,
    pub(crate) expected_version: u64,
    pub(crate) action: String,
    #[serde(default)]
    pub(super) question_id: Option<String>,
    #[serde(default)]
    pub(super) answer: Option<String>,
    #[serde(default)]
    pub(super) skip: Option<bool>,
    #[serde(default)]
    pub(super) proposal: Option<super::task_preparation::ProposalInput>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TaskDelete {
    expected_version: u64,
}

#[derive(Deserialize)]
struct ScheduledTaskTarget {
    project_id: String,
    title: String,
    request: String,
    criteria: Vec<String>,
    workflow_id: String,
}

impl ScheduledTaskTarget {
    fn input(self, command_id: String) -> TaskInput {
        TaskInput {
            command_id,
            expected_version: 0,
            title: self.title,
            request: self.request,
            criteria: self.criteria,
            project_id: self.project_id,
            preferred_process_id: Some(self.workflow_id),
            workflow_selection: "pinned".into(),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TaskListQuery {
    project_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TaskIdArgument {
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TaskVersionArgument {
    expected_version: u64,
}

impl TaskInput {
    fn validate_for(&mut self, caller: Option<&Caller>) -> Result<()> {
        if caller.is_some() && self.criteria.iter().any(|item| item.contains(['\r', '\n'])) {
            return Err(AppError::Validation(
                "Agent Task criteria must be single-line.".into(),
            ));
        }
        self.validate()?;
        if caller.is_some()
            && (self.title.chars().count() > 80
                || self.request.chars().count() > 500
                || self.criteria.len() > 5
                || self.criteria.iter().any(|item| item.chars().count() > 160))
        {
            return Err(AppError::Validation(
                "Agent Tasks require a title up to 80 characters, request up to 500 characters and 1 to 5 single-line criteria up to 160 characters each.".into(),
            ));
        }
        Ok(())
    }

    fn validate(&mut self) -> Result<()> {
        validate_command_id(&self.command_id)?;
        if !matches!(
            self.workflow_selection.as_str(),
            "auto" | "pinned" | "adaptive"
        ) || (self.workflow_selection == "pinned" && self.preferred_process_id.is_none())
            || (self.workflow_selection == "adaptive" && self.preferred_process_id.is_some())
        {
            return Err(AppError::Validation(
                "workflowSelection must be auto, pinned (with a Workflow), or adaptive (without one).".into(),
            ));
        }
        for (name, value, limit) in [
            ("title", self.title.as_str(), 128),
            ("request", self.request.as_str(), 8192),
            ("projectId", self.project_id.as_str(), 128),
        ] {
            if value.trim().is_empty() || value.len() > limit {
                return Err(AppError::Validation(format!(
                    "{name} must contain 1 to {limit} bytes."
                )));
            }
        }
        self.title = self.title.trim().to_owned();
        self.request = self.request.trim().to_owned();
        self.project_id = self.project_id.trim().to_owned();
        if self.criteria.is_empty()
            || self.criteria.len() > MAX_TASK_CRITERIA
            || self
                .criteria
                .iter()
                .any(|item| item.trim().is_empty() || item.len() > 4096)
        {
            return Err(AppError::Validation(
                "criteria require 1 to 32 nonempty items, each at most 4096 bytes.".into(),
            ));
        }
        self.criteria = self
            .criteria
            .iter()
            .map(|item| item.trim().to_owned())
            .collect();
        if let Some(id) = &mut self.preferred_process_id {
            *id = id.trim().to_owned();
            if id.is_empty() || id.len() > 128 {
                return Err(AppError::Validation(
                    "preferredProcessId must contain 1 to 128 bytes.".into(),
                ));
            }
        }
        Ok(())
    }
}

fn auto_selection() -> String {
    "auto".into()
}

pub(super) fn validate_command_id(id: &str) -> Result<()> {
    if id.trim().is_empty() || id.len() > 128 {
        return Err(AppError::Validation(
            "commandId must contain 1 to 128 bytes.".into(),
        ));
    }
    Ok(())
}

pub(crate) async fn list(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    agent: crate::routes::RequestCaller,
    Query(query): Query<TaskListQuery>,
) -> std::result::Result<Json<Value>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    let caller = agent.caller();
    let items = state
        .orchestration
        .list_tasks(&owner, caller.as_ref(), query.project_id.as_deref())
        .await
        .map_err(api_error)?;
    Ok(Json(json!({ "items": items })))
}

pub(crate) async fn create(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    agent: crate::routes::RequestCaller,
    Json(input): Json<TaskInput>,
) -> std::result::Result<Json<Value>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    let caller = agent.caller();
    Ok(Json(
        state
            .orchestration
            .create_task(&owner, caller.as_ref(), input)
            .await
            .map_err(api_error)?,
    ))
}

pub(crate) async fn get(
    Path(id): Path<String>,
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    agent: crate::routes::RequestCaller,
) -> std::result::Result<Json<Value>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    let caller = agent.caller();
    Ok(Json(
        state
            .orchestration
            .get_task(&owner, caller.as_ref(), &id)
            .await
            .map_err(api_error)?,
    ))
}

pub(crate) async fn update(
    Path(id): Path<String>,
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    agent: crate::routes::RequestCaller,
    Json(input): Json<TaskInput>,
) -> std::result::Result<Json<Value>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    let caller = agent.caller();
    Ok(Json(
        state
            .orchestration
            .update_task(&owner, caller.as_ref(), &id, input)
            .await
            .map_err(api_error)?,
    ))
}

pub(crate) async fn delete(
    Path(id): Path<String>,
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    agent: crate::routes::RequestCaller,
    Json(request): Json<TaskDelete>,
) -> std::result::Result<StatusCode, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    let caller = agent.caller();
    state
        .orchestration
        .delete_task(&owner, caller.as_ref(), &id, request.expected_version)
        .await
        .map_err(api_error)?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn command(
    Path(id): Path<String>,
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    agent: crate::routes::RequestCaller,
    Json(request): Json<TaskCommand>,
) -> std::result::Result<Json<Value>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    let caller = agent.caller();
    Ok(Json(
        state
            .orchestration
            .command_task(&owner, caller.as_ref(), &id, &request)
            .await
            .map_err(api_error)?,
    ))
}

pub(super) fn api_error(error: AppError) -> PilotApiError {
    match error {
        AppError::Conflict(code) => PilotApiError::new(
            StatusCode::CONFLICT,
            &code,
            "Task changed or cannot perform that action in its current state.",
        ),
        AppError::NotFound(_) => PilotApiError::new(
            StatusCode::NOT_FOUND,
            "task_not_found",
            "Task or Project was not found.",
        ),
        AppError::Validation(message) => {
            PilotApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid_task", &message)
        }
        other => PilotApiError::Application(other),
    }
}

impl OrchestrationService {
    pub(crate) async fn validate_scheduled_task(&self, target: &Value) -> Result<()> {
        let target: ScheduledTaskTarget = serde_json::from_value(target.clone())
            .map_err(|_| AppError::Validation("invalid scheduled Task target".into()))?;
        let mut input = target.input("cron-validation".into());
        input.validate()?;
        let owner = self.graph_owner()?;
        let mut tx = self.store.pool().begin_with("BEGIN IMMEDIATE").await?;
        validate_project_and_process(
            &mut tx,
            owner,
            &input.project_id,
            input.preferred_process_id.as_deref(),
        )
        .await?;
        let process = process_snapshot(
            &mut tx,
            owner,
            input.preferred_process_id.as_deref().unwrap_or_default(),
        )
        .await?;
        if !process.available() {
            return Err(AppError::Conflict("preferred_process_disabled".into()));
        }
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn start_scheduled_task(
        &self,
        target: &Value,
        cron_run: &str,
    ) -> Result<Value> {
        let target: ScheduledTaskTarget = serde_json::from_value(target.clone())
            .map_err(|_| AppError::Validation("invalid scheduled Task target".into()))?;
        let owner = self.graph_owner()?;
        let input = target.input(format!("cron-{cron_run}-create"));
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM tasks WHERE owner_id=? AND create_command_id=?)",
        )
        .bind(owner)
        .bind(&input.command_id)
        .fetch_one(self.store.pool())
        .await?;
        if !exists {
            let target = json!({"project_id": input.project_id, "title": input.title, "request": input.request, "criteria": input.criteria, "workflow_id": input.preferred_process_id});
            self.validate_scheduled_task(&target).await?;
        }
        let task = self
            .create_task(owner, None, input)
            .await
            .map_err(|error| {
                AppError::Agent(format!("scheduled Task creation needs retry: {error}"))
            })?;
        let id = task["id"]
            .as_str()
            .ok_or_else(|| AppError::Agent("scheduled Task has no id".into()))?;
        let started = self
            .command_task(
                owner,
                None,
                id,
                &TaskCommand {
                    command_id: format!("cron-{cron_run}-start"),
                    expected_version: 0,
                    action: "start".into(),
                    ..Default::default()
                },
            )
            .await;
        match started {
            Ok(mut started) => {
                started["taskId"] = json!(id);
                Ok(started)
            }
            Err(error) => {
                let message = match error {
                    AppError::Conflict(ref code) if code == "preferred_process_disabled" => {
                        "The selected Workflow is unavailable or not approved."
                    }
                    AppError::NotFound(_) => {
                        "The selected Workflow or Task is no longer available."
                    }
                    AppError::Conflict(ref code)
                        if code == "version_conflict" || code == "task_not_draft" =>
                    {
                        "The Task was changed before it could start."
                    }
                    _ => "The Task could not start; it will be retried.",
                };
                Ok(json!({"taskId": id, "startError": message}))
            }
        }
    }

    pub(crate) async fn inspect_scheduled_task(&self, id: &str) -> Result<Value> {
        self.task_get(self.graph_owner()?, id).await
    }

    /// Agent/catalog admission, including caller-scoped request identity and bounded output.
    pub(crate) async fn invoke_task_command(
        &self,
        owner: &str,
        caller: Option<&Caller>,
        operation: &str,
        request_id: &str,
        mut arguments: Value,
    ) -> Result<Value> {
        validate_command_id(request_id)?;
        let identity = caller.map(|caller| {
            (
                &caller.actor,
                &caller.turn,
                &caller.session,
                &caller.run,
                &caller.root_session,
                &caller.root_run,
                &caller.conversation,
                &caller.root_conversation,
            )
        });
        let command_id = command_digest("task_catalog_request", &(operation, identity, request_id))
            .map_err(|_| AppError::Validation("invalid Task request identity".into()))?;
        let object = arguments
            .as_object_mut()
            .ok_or_else(|| AppError::Validation("Task arguments must be an object.".into()))?;
        if object.contains_key("commandId") || object.contains_key("action") {
            return Err(AppError::Validation(
                "Task command identity and action come from admission.".into(),
            ));
        }
        match operation {
            "task.list" => {
                let query: TaskListQuery = parse_task_arguments(arguments)?;
                let items = self
                    .list_tasks(owner, caller, query.project_id.as_deref())
                    .await?;
                Ok(
                    json!({"items": items.iter().map(task_summary).collect::<Vec<_>>(), "replayed":false}),
                )
            }
            "task.get" => {
                let query: TaskIdArgument = parse_task_arguments(arguments)?;
                let task = self.get_task(owner, caller, &query.id).await?;
                let mut detail = task_summary(&task);
                for field in [
                    "request",
                    "criteria",
                    "projectId",
                    "preferredProcessId",
                    "workflowSelection",
                ] {
                    detail[field] = task[field].clone();
                }
                detail["replayed"] = json!(false);
                Ok(detail)
            }
            "task.create" => {
                object.insert("commandId".into(), json!(command_id));
                object.entry("expectedVersion").or_insert_with(|| json!(0));
                let input: TaskInput = parse_task_arguments(arguments)?;
                let task = self.create_task(owner, caller, input).await?;
                Ok(task_summary(&task))
            }
            "task.update" | "task.delete" | "task.start" | "task.resume" | "task.cancel" => {
                let id = object
                    .remove("id")
                    .and_then(|id| id.as_str().map(str::to_owned))
                    .filter(|id| !id.trim().is_empty())
                    .ok_or_else(|| AppError::Validation("Task id is required.".into()))?;
                match operation {
                    "task.update" => {
                        object.insert("commandId".into(), json!(command_id));
                        let patch: TaskPatch = parse_task_arguments(arguments)?;
                        let task = self.patch_task(owner, caller, &id, patch).await?;
                        Ok(task_summary(&task))
                    }
                    "task.delete" => {
                        let version: TaskVersionArgument = parse_task_arguments(arguments)?;
                        self.delete_task_command(
                            owner,
                            caller,
                            &id,
                            &TaskDeleteCommand {
                                command_id,
                                expected_version: version.expected_version,
                            },
                        )
                        .await
                    }
                    _ => {
                        let version: TaskVersionArgument = parse_task_arguments(arguments)?;
                        let task = self
                            .command_task(
                                owner,
                                caller,
                                &id,
                                &TaskCommand {
                                    command_id,
                                    expected_version: version.expected_version,
                                    action: operation.trim_start_matches("task.").into(),
                                    ..Default::default()
                                },
                            )
                            .await?;
                        Ok(task_summary(&task))
                    }
                }
            }
            _ => Err(AppError::Validation("Unknown Task command.".into())),
        }
    }

    /// The Tasks of a Project, or all; an agent working in a Project sees only that Project's.
    pub(crate) async fn list_tasks(
        &self,
        owner: &str,
        caller: Option<&Caller>,
        project: Option<&str>,
    ) -> Result<Vec<Value>> {
        let project = caller::bind_project(caller, project)?;
        self.task_list(owner, project.as_deref()).await
    }

    pub(crate) async fn get_task(
        &self,
        owner: &str,
        caller: Option<&Caller>,
        id: &str,
    ) -> Result<Value> {
        self.ensure_task_project(owner, id, caller.and_then(|c| c.project.as_deref()))
            .await?;
        let task = self.task_get(owner, id).await?;
        caller::bind_project(caller, task["projectId"].as_str())?;
        Ok(task)
    }

    /// Creates a draft Task in a Project; the same command identity replays its receipt.
    pub(crate) async fn create_task(
        &self,
        owner: &str,
        caller: Option<&Caller>,
        mut input: TaskInput,
    ) -> Result<Value> {
        caller::may_control(caller, "Tasks")?;
        input.validate_for(caller)?;
        caller::bind_project(caller, Some(&input.project_id))?;
        self.task_create(owner, caller, input).await
    }

    /// Replaces a draft Task; it cannot move to another Project than the caller's.
    pub(crate) async fn update_task(
        &self,
        owner: &str,
        caller: Option<&Caller>,
        id: &str,
        mut input: TaskInput,
    ) -> Result<Value> {
        caller::may_control(caller, "Tasks")?;
        input.validate_for(caller)?;
        caller::bind_project(caller, Some(&input.project_id))?;
        self.ensure_task_project(owner, id, caller.and_then(|c| c.project.as_deref()))
            .await?;
        self.task_update(owner, caller, id, input).await
    }

    /// Merges a nonempty patch under the same write lock as version admission.
    pub(crate) async fn patch_task(
        &self,
        owner: &str,
        caller: Option<&Caller>,
        id: &str,
        patch: TaskPatch,
    ) -> Result<Value> {
        caller::may_control(caller, "Tasks")?;
        validate_command_id(&patch.command_id)?;
        if patch.title.is_none()
            && patch.request.is_none()
            && patch.criteria.is_none()
            && patch.project_id.is_none()
            && patch.preferred_process_id.is_none()
            && patch.workflow_selection.is_none()
        {
            return Err(AppError::Validation("Task patch must not be empty.".into()));
        }
        let digest = command_digest("task_patch", &(id, &patch))
            .map_err(|_| AppError::Validation("invalid Task patch".into()))?;
        let mut tx = self.store.pool().begin_with("BEGIN IMMEDIATE").await?;
        let row = task_row(&mut tx, owner, id).await?;
        caller::bind_project(caller, Some(&row.get::<String, _>("project_id")))?;
        if receipt(&mut tx, owner, id, &patch.command_id, "update", &digest)
            .await?
            .is_some()
        {
            tx.commit().await?;
            let mut task = self.get_task(owner, caller, id).await?;
            task["replayed"] = json!(true);
            return Ok(task);
        }
        check_version_state(&row, patch.expected_version, &["draft"])?;
        let mut input = TaskInput {
            command_id: patch.command_id,
            expected_version: patch.expected_version,
            title: patch.title.unwrap_or_else(|| row.get("title")),
            request: patch.request.unwrap_or_else(|| row.get("request")),
            criteria: match patch.criteria {
                Some(criteria) => criteria,
                None => serde_json::from_str(&row.get::<String, _>("criteria_json"))
                    .map_err(|_| AppError::Agent("Stored Task criteria are invalid.".into()))?,
            },
            project_id: patch.project_id.unwrap_or_else(|| row.get("project_id")),
            preferred_process_id: patch
                .preferred_process_id
                .unwrap_or_else(|| row.get("preferred_process_id")),
            workflow_selection: patch
                .workflow_selection
                .unwrap_or_else(|| row.get("workflow_selection")),
        };
        input.validate_for(caller)?;
        caller::bind_project(caller, Some(&input.project_id))?;
        apply_task_update(&mut tx, owner, id, &input, &digest).await?;
        tx.commit().await?;
        let mut task = self.get_task(owner, caller, id).await?;
        task["replayed"] = json!(false);
        Ok(task)
    }

    /// Hides a settled Task while retaining its execution history.
    pub(crate) async fn delete_task(
        &self,
        owner: &str,
        caller: Option<&Caller>,
        id: &str,
        expected_version: u64,
    ) -> Result<()> {
        caller::may_control(caller, "Tasks")?;
        let mut tx = self.store.pool().begin_with("BEGIN IMMEDIATE").await?;
        let row = task_row(&mut tx, owner, id).await?;
        caller::bind_project(caller, Some(&row.get::<String, _>("project_id")))?;
        apply_task_delete(&mut tx, owner, id, &row, expected_version).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Replays the original deletion outcome even after the Task is hidden.
    pub(crate) async fn delete_task_command(
        &self,
        owner: &str,
        caller: Option<&Caller>,
        id: &str,
        request: &TaskDeleteCommand,
    ) -> Result<Value> {
        caller::may_control(caller, "Tasks")?;
        validate_command_id(&request.command_id)?;
        let digest = command_digest("task_delete", &(id, request.expected_version))
            .map_err(|_| AppError::Validation("invalid Task delete".into()))?;
        let mut tx = self.store.pool().begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query("SELECT * FROM tasks WHERE owner_id=? AND task_id=?")
            .bind(owner)
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| AppError::NotFound("Task".into()))?;
        caller::bind_project(caller, Some(&row.get::<String, _>("project_id")))?;
        if let Some(mut response) =
            receipt(&mut tx, owner, id, &request.command_id, "delete", &digest).await?
        {
            response["replayed"] = json!(true);
            tx.commit().await?;
            return Ok(response);
        }
        if row.get::<Option<String>, _>("deleted_at").is_some() {
            return Err(AppError::NotFound("Task".into()));
        }
        apply_task_delete(&mut tx, owner, id, &row, request.expected_version).await?;
        let response = json!({"id":id, "deleted":true, "version":request.expected_version + 1, "replayed":false});
        sqlx::query("INSERT INTO task_command_receipts(owner_id,task_id,command_id,operation,payload_digest,response_json,created_at) VALUES(?,?,?,'delete',?,?,?)")
            .bind(owner).bind(id).bind(&request.command_id).bind(&digest).bind(response.to_string())
            .bind(chrono::Utc::now().to_rfc3339()).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(response)
    }

    /// Starts, pauses, resumes or cancels a Task.
    pub(crate) async fn command_task(
        &self,
        owner: &str,
        caller: Option<&Caller>,
        id: &str,
        request: &TaskCommand,
    ) -> Result<Value> {
        caller::may_control(caller, "Tasks")?;
        if matches!(request.action.as_str(), "start" | "resume") {
            if let Some(caller) = caller {
                caller.permission_policy.ensure_supported()?;
            }
        }
        if caller.is_some() && matches!(request.action.as_str(), "answer" | "approve") {
            return Err(AppError::Validation(
                "Only the operator answers Preparation questions or approves a Proposal.".into(),
            ));
        }
        validate_command_id(&request.command_id)?;
        self.ensure_task_project(owner, id, caller.and_then(|c| c.project.as_deref()))
            .await?;
        self.task_command(owner, caller, id, request).await
    }

    pub(super) async fn task_list(&self, owner: &str, project: Option<&str>) -> Result<Vec<Value>> {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT task_id FROM tasks WHERE owner_id=? AND deleted_at IS NULL AND (? IS NULL OR project_id=?) ORDER BY updated_at DESC,task_id LIMIT 200",
        )
        .bind(owner).bind(project).bind(project).fetch_all(self.store.pool()).await?;
        let mut items = Vec::with_capacity(ids.len());
        for id in ids {
            let mut detail = match self.task_get(owner, &id).await {
                Ok(detail) => detail,
                Err(AppError::NotFound(_)) => continue,
                Err(error) => return Err(error),
            };
            if project.is_some_and(|project| detail["projectId"].as_str() != Some(project)) {
                continue;
            }
            if let Some(object) = detail.as_object_mut() {
                object.remove("phases");
            }
            items.push(detail);
        }
        Ok(items)
    }

    pub(super) async fn task_get(&self, owner: &str, id: &str) -> Result<Value> {
        // Read in one transaction so the Task and its Preparation come from one snapshot.
        let mut read = self.store.pool().begin().await?;
        let row = sqlx::query(
            "SELECT * FROM tasks WHERE owner_id=? AND task_id=? AND deleted_at IS NULL",
        )
        .bind(owner)
        .bind(id)
        .fetch_optional(&mut *read)
        .await?
        .ok_or_else(|| AppError::NotFound("Task".into()))?;
        let phase_rows = sqlx::query(
            "SELECT * FROM task_phases WHERE owner_id=? AND task_id=? ORDER BY ordinal",
        )
        .bind(owner)
        .bind(id)
        .fetch_all(&mut *read)
        .await?;
        let started_at = phase_rows
            .first()
            .map(|phase| phase.get::<String, _>("created_at"));
        let mut phases = Vec::with_capacity(phase_rows.len());
        let mut current_process_name = None;
        // The saved Workflow a phase runs; a Task-local adaptive process has none.
        let mut current_process_id = None;
        for phase in phase_rows {
            let phase_state: String = phase.get("state");
            let workflow_id: Option<String> = phase.get("workflow_id");
            if phase_state == "completed" && workflow_id.is_none() {
                // A successful routing-only completion after prior evidence is a
                // planner decision, not an executed Workflow phase for the UI.
                continue;
            }
            let snapshot = phase
                .get::<Option<String>, _>("process_snapshot_json")
                .map(|encoded| serde_json::from_str::<Value>(&encoded).unwrap_or(Value::Null))
                .unwrap_or(Value::Null);
            current_process_name = snapshot["name"].as_str().map(str::to_owned);
            current_process_id = (snapshot["mode"] == "fixed")
                .then(|| snapshot["id"].as_str().map(str::to_owned))
                .flatten();
            let batch_rows=sqlx::query("SELECT b.ordinal,b.workflow_id,w.state,w.reason FROM task_script_batches b LEFT JOIN works w ON w.work_id=b.workflow_id WHERE b.phase_id=? ORDER BY b.ordinal").bind(phase.get::<String,_>("phase_id")).fetch_all(&mut *read).await?;
            let batches:Vec<Value>=batch_rows.into_iter().map(|b|json!({"ordinal":b.get::<i64,_>("ordinal"),"workflowId":b.get::<String,_>("workflow_id"),"state":b.get::<Option<String>,_>("state").unwrap_or_else(||"planned".into()),"reason":b.get::<Option<String>,_>("reason")})).collect();
            phases.push(json!({
                "id": phase.get::<String,_>("phase_id"),
                "ordinal": phase.get::<i64,_>("ordinal"),
                "process": snapshot,
                "workflowId": workflow_id,
                "batches": batches,
                "state": phase_state,
                "summary": phase.get::<Option<String>,_>("summary"),
                "reason": phase.get::<Option<String>,_>("reason"),
                "createdAt": phase.get::<String,_>("created_at"),
                "updatedAt": phase.get::<String,_>("updated_at"),
            }));
        }
        let criteria: Value = serde_json::from_str(&row.get::<String, _>("criteria_json"))
            .map_err(|_| AppError::Agent("Stored Task criteria are invalid.".into()))?;
        let preparation = Self::preparation_json(&mut read, owner, id).await?;
        Ok(json!({
            "originConversationId": row.get::<Option<String>,_>("origin_conversation_id"),
            "source": if preparation.is_some() { "idea" } else { "written" },
            "preparation": preparation,
            "id": row.get::<String,_>("task_id"),
            "version": row.get::<i64,_>("version"),
            "title": row.get::<String,_>("title"),
            "request": row.get::<String,_>("request"),
            "criteria": criteria,
            "projectId": row.get::<String,_>("project_id"),
            "preferredProcessId": row.get::<Option<String>,_>("preferred_process_id"),
            "workflowSelection":row.get::<String,_>("workflow_selection"),
            "state": row.get::<String,_>("state"),
            "reason": row.get::<Option<String>,_>("reason"),
            "result": row.get::<Option<String>,_>("result"),
            "currentProcessName": current_process_name,
            "currentProcessId": current_process_id,
            "phaseCount": phases.len(),
            "startedAt": started_at,
            "createdAt": row.get::<String,_>("created_at"),
            "updatedAt": row.get::<String,_>("updated_at"),
            "phases": phases,
        }))
    }

    async fn task_create(
        &self,
        owner: &str,
        caller: Option<&Caller>,
        input: TaskInput,
    ) -> Result<Value> {
        let digest = command_digest(
            "task_create",
            &(
                &input.title,
                &input.request,
                &input.criteria,
                &input.project_id,
                &input.preferred_process_id,
                &input.workflow_selection,
            ),
        )
        .map_err(|_| AppError::Validation("invalid Task payload".into()))?;
        if input.expected_version != 0 {
            return Err(AppError::Conflict("version_conflict".into()));
        }
        let mut tx = self.store.pool().begin_with("BEGIN IMMEDIATE").await?;
        if let Some(existing) = sqlx::query("SELECT task_id,project_id,create_payload_digest FROM tasks WHERE owner_id=? AND create_command_id=?")
            .bind(owner).bind(&input.command_id).fetch_optional(&mut *tx).await? {
            caller::bind_project(caller, Some(&existing.get::<String, _>("project_id")))?;
            if existing.get::<String,_>("create_payload_digest") != digest {
                return Err(AppError::Conflict("command_content_conflict".into()));
            }
            let id: String = existing.get("task_id");
            tx.commit().await?;
            let mut task = self.get_task(owner, caller, &id).await?;
            task["replayed"] = json!(true);
            return Ok(task);
        }
        validate_project_and_process(
            &mut tx,
            owner,
            &input.project_id,
            input.preferred_process_id.as_deref(),
        )
        .await?;
        let origin = task_origin(&mut tx, caller).await?;
        let id = format!("task_{}", uuid::Uuid::new_v4().simple());
        let now = chrono::Utc::now().to_rfc3339();
        sqlx::query("INSERT INTO tasks(task_id,owner_id,create_command_id,create_payload_digest,version,title,request,criteria_json,project_id,preferred_process_id,workflow_selection,state,created_at,updated_at,origin_conversation_id) VALUES(?,?,?,?,0,?,?,?,?,?,?,'draft',?,?,?)")
            .bind(&id).bind(owner).bind(&input.command_id).bind(&digest).bind(&input.title)
            .bind(&input.request).bind(serde_json::to_string(&input.criteria).map_err(|_| AppError::Validation("invalid Task criteria".into()))?)
            .bind(&input.project_id).bind(&input.preferred_process_id).bind(&input.workflow_selection).bind(&now).bind(&now).bind(&origin).execute(&mut *tx).await?;
        tx.commit().await?;
        let mut task = self.get_task(owner, caller, &id).await?;
        task["replayed"] = json!(false);
        Ok(task)
    }

    async fn task_update(
        &self,
        owner: &str,
        caller: Option<&Caller>,
        id: &str,
        input: TaskInput,
    ) -> Result<Value> {
        let digest = command_digest(
            "task_update",
            &(
                id,
                input.expected_version,
                &input.title,
                &input.request,
                &input.criteria,
                &input.project_id,
                &input.preferred_process_id,
                &input.workflow_selection,
            ),
        )
        .map_err(|_| AppError::Validation("invalid Task payload".into()))?;
        let mut tx = self.store.pool().begin_with("BEGIN IMMEDIATE").await?;
        let row = task_row(&mut tx, owner, id).await?;
        caller::bind_project(caller, Some(&row.get::<String, _>("project_id")))?;
        if receipt(&mut tx, owner, id, &input.command_id, "update", &digest)
            .await?
            .is_some()
        {
            tx.commit().await?;
            let mut task = self.get_task(owner, caller, id).await?;
            task["replayed"] = json!(true);
            return Ok(task);
        }
        check_version_state(&row, input.expected_version, &["draft"])?;
        apply_task_update(&mut tx, owner, id, &input, &digest).await?;
        tx.commit().await?;
        let mut task = self.get_task(owner, caller, id).await?;
        task["replayed"] = json!(false);
        Ok(task)
    }

    async fn task_command(
        &self,
        owner: &str,
        caller: Option<&Caller>,
        id: &str,
        request: &TaskCommand,
    ) -> Result<Value> {
        let action = request.action.as_str();
        if !matches!(action, "start" | "cancel" | "resume" | "answer" | "approve") {
            return Err(AppError::Validation(
                "action must be start, cancel, resume, answer or approve".into(),
            ));
        }
        if action != "answer"
            && (request.question_id.is_some() || request.answer.is_some() || request.skip.is_some())
            || action != "approve" && request.proposal.is_some()
        {
            return Err(AppError::Validation(format!(
                "{action} takes no answer or proposal."
            )));
        }
        let digest = command_digest(
            "task_command",
            &(
                id,
                request.expected_version,
                action,
                &request.question_id,
                &request.answer,
                request.skip,
                request
                    .proposal
                    .as_ref()
                    .and_then(|proposal| serde_json::to_value(proposal).ok()),
            ),
        )
        .map_err(|_| AppError::Validation("invalid Task command".into()))?;
        let mut tx = self.store.pool().begin_with("BEGIN IMMEDIATE").await?;
        let row = task_row(&mut tx, owner, id).await?;
        caller::bind_project(caller, Some(&row.get::<String, _>("project_id")))?;
        if receipt(&mut tx, owner, id, &request.command_id, action, &digest)
            .await?
            .is_some()
        {
            tx.commit().await?;
            let mut task = self.get_task(owner, caller, id).await?;
            task["replayed"] = json!(true);
            return Ok(task);
        }
        let state: String = row.get("state");
        check_version(&row, request.expected_version)?;
        let now = chrono::Utc::now().to_rfc3339();
        match action {
            "start" => {
                if state != "draft" {
                    return Err(AppError::Conflict("task_not_draft".into()));
                }
                let preferred: Option<String> = row.get("preferred_process_id");
                let catalog = process_catalog_snapshot(&mut tx, owner).await?;
                let process = if let Some(id) = preferred.as_deref() {
                    let definition = catalog
                        .iter()
                        .find(|process| process.id == id)
                        .cloned()
                        .ok_or_else(|| AppError::NotFound("Workflow process".into()))?;
                    if !definition.available() {
                        return Err(AppError::Conflict("preferred_process_disabled".into()));
                    }
                    if row.get::<String, _>("workflow_selection") == "adaptive" {
                        return Err(AppError::Conflict(
                            "adaptive_selection_rejects_workflow".into(),
                        ));
                    }
                    Some(definition)
                } else {
                    None
                };
                sqlx::query("UPDATE tasks SET state='planning',reason=NULL,version=version+1,updated_at=? WHERE owner_id=? AND task_id=? AND version=?")
                    .bind(&now).bind(owner).bind(id).bind(request.expected_version as i64).execute(&mut *tx).await?;
                insert_phase(&mut tx, owner, id, 0, process.as_ref(), &catalog, &now).await?;
            }
            "cancel" => {
                if matches!(state.as_str(), "completed" | "cancelled") {
                    return Err(AppError::Conflict("task_terminal".into()));
                }
                let workflow: Option<String> = sqlx::query_scalar("SELECT workflow_id FROM task_phases WHERE task_id=? ORDER BY ordinal DESC LIMIT 1")
                    .bind(id).fetch_optional(&mut *tx).await?.flatten();
                let next_state = if workflow.is_some() {
                    "cancelling"
                } else {
                    "cancelled"
                };
                let reason = if workflow.is_some() {
                    "Child Workflow cancellation is in progress."
                } else {
                    "Cancelled before a child Workflow started."
                };
                sqlx::query("UPDATE tasks SET state=?,reason=?,version=version+1,updated_at=? WHERE owner_id=? AND task_id=? AND version=?")
                    .bind(next_state).bind(reason).bind(&now).bind(owner).bind(id).bind(request.expected_version as i64).execute(&mut *tx).await?;
                if workflow.is_none() {
                    publish_task_outcome(&mut tx, owner, id, "cancelled", reason, &now).await?;
                    sqlx::query("UPDATE task_phases SET state='cancelled',reason=?,updated_at=? WHERE owner_id=? AND task_id=? AND state IN ('planning','planned')")
                        .bind(reason).bind(&now).bind(owner).bind(id).execute(&mut *tx).await?;
                    sqlx::query("UPDATE task_preparations SET state='cancelled',updated_at=? WHERE owner_id=? AND task_id=? AND state NOT IN ('approved','cancelled')")
                        .bind(&now).bind(owner).bind(id).execute(&mut *tx).await?;
                }
            }
            "answer" => {
                super::task_preparation::answer_question(&mut tx, owner, id, &state, request, &now)
                    .await?;
            }
            "approve" => {
                super::task_preparation::approve_proposal(
                    &mut tx, owner, id, &state, request, &now,
                )
                .await?;
            }
            "resume"
                if state == "needs_attention"
                    && super::task_preparation::open_preparation(&mut tx, owner, id)
                        .await?
                        .is_some() =>
            {
                let preparation = super::task_preparation::open_preparation(&mut tx, owner, id)
                    .await?
                    .unwrap_or_default();
                if !matches!(preparation.as_str(), "reading" | "proposing") {
                    return Err(AppError::Conflict("preparation_waits_for_operator".into()));
                }
                sqlx::query("UPDATE tasks SET state='planning',reason=NULL,version=version+1,updated_at=? WHERE owner_id=? AND task_id=? AND version=?")
                    .bind(&now).bind(owner).bind(id).bind(request.expected_version as i64).execute(&mut *tx).await?;
            }
            "resume" => {
                if state != "needs_attention" {
                    return Err(AppError::Conflict("task_not_recoverable".into()));
                }
                let latest = sqlx::query(
                    "SELECT phase_id,ordinal,process_snapshot_json,catalog_snapshot_json,graph_json,workflow_id,state \
                     FROM task_phases WHERE owner_id=? AND task_id=? ORDER BY ordinal DESC LIMIT 1",
                )
                .bind(owner)
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or_else(|| AppError::Conflict("task_phase_missing".into()))?;
                let latest_id: String = latest.get("phase_id");
                recover_settled_prior_children(&mut tx, owner, id, &latest_id).await?;

                let graph_json: Option<String> = latest.get("graph_json");
                let workflow_id: Option<String> = sqlx::query_scalar("SELECT workflow_id FROM task_script_batches WHERE phase_id=? ORDER BY ordinal DESC LIMIT 1").bind(&latest_id).fetch_optional(&mut *tx).await?.or_else(||latest.get("workflow_id"));
                let latest_state: String = latest.get("state");
                if graph_json.is_some() || workflow_id.is_some() {
                    if graph_json.is_none() {
                        return Err(AppError::Conflict("child_recovery_required".into()));
                    }
                    let mut phase_state = "planned";
                    let mut task_state = "running";
                    if let Some(workflow) = workflow_id.as_deref() {
                        let child = sqlx::query(
                            "SELECT state,reason FROM works WHERE owner_id=? AND work_id=?",
                        )
                        .bind(owner)
                        .bind(workflow)
                        .fetch_optional(&mut *tx)
                        .await?;
                        match child {
                            None => {}
                            Some(child) => {
                                let child_state: String = child.get("state");
                                let child_reason: String = child.get("reason");
                                if child_reason == "deleted" {
                                    return Err(AppError::Conflict(
                                        "child_recovery_required".into(),
                                    ));
                                } else if matches!(child_state.as_str(), "completed" | "failed") {
                                    ensure_settled_task_children(&mut tx, owner, id).await?;
                                    phase_state = if child_state == "completed" {
                                        "completed"
                                    } else {
                                        "needs_attention"
                                    };
                                } else if child_state == "queued" && child_reason == "draft" {
                                    phase_state = "planned";
                                } else {
                                    return Err(AppError::Conflict(
                                        "child_recovery_required".into(),
                                    ));
                                }
                            }
                        }
                    }
                    sqlx::query("UPDATE task_phases SET state=?,reason=NULL,updated_at=? WHERE owner_id=? AND phase_id=?")
                        .bind(phase_state).bind(&now).bind(owner).bind(&latest_id).execute(&mut *tx).await?;

                    // An unknown outcome-planner response is never replayed. Retain its
                    // completed child evidence and open a fresh planning identity instead.
                    let outcome_attention: bool = sqlx::query_scalar(
                        "SELECT EXISTS(SELECT 1 FROM task_planner_calls WHERE owner_id=? AND phase_id=? AND stage='outcome' AND state='needs_attention')",
                    )
                    .bind(owner)
                    .bind(&latest_id)
                    .fetch_one(&mut *tx)
                    .await?;
                    if matches!(phase_state, "completed" | "needs_attention") && outcome_attention {
                        let ordinal = latest.get::<i64, _>("ordinal") + 1;
                        if ordinal as usize >= MAX_TASK_PHASES {
                            return Err(AppError::Conflict("task_phase_limit_reached".into()));
                        }
                        // The rejected outcome request owns the catalog it actually
                        // considered. Reusing the older execution-phase snapshot here
                        // would silently roll back process versions after recovery.
                        let request_json: String = sqlx::query_scalar(
                            "SELECT request_json FROM task_planner_calls WHERE owner_id=? AND phase_id=? AND stage='outcome' AND state='needs_attention'",
                        )
                        .bind(owner)
                        .bind(&latest_id)
                        .fetch_one(&mut *tx)
                        .await?;
                        let request: Value = serde_json::from_str(&request_json).map_err(|_| {
                            AppError::Validation("invalid persisted Task planning request".into())
                        })?;
                        let catalog_snapshot = request
                            .get("processes")
                            .filter(|catalog| catalog.is_array())
                            .map(|catalog| catalog.to_string())
                            .ok_or_else(|| {
                                AppError::Conflict("process_catalog_snapshot_missing".into())
                            })?;
                        insert_phase_snapshots(
                            &mut tx,
                            owner,
                            id,
                            ordinal,
                            None,
                            Some(&catalog_snapshot),
                            &now,
                        )
                        .await?;
                        task_state = "planning";
                    }
                    sqlx::query("UPDATE tasks SET state=?,reason=NULL,version=version+1,updated_at=? WHERE owner_id=? AND task_id=? AND version=?")
                        .bind(task_state).bind(&now).bind(owner).bind(id).bind(request.expected_version as i64).execute(&mut *tx).await?;
                } else {
                    if !matches!(latest_state.as_str(), "planning" | "needs_attention") {
                        return Err(AppError::Conflict("child_recovery_required".into()));
                    }
                    let script_policy = latest
                        .get::<Option<String>, _>("process_snapshot_json")
                        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                        .is_some_and(|p| p["mode"].is_string());
                    if script_policy || row.get::<String, _>("workflow_selection") == "adaptive" {
                        sqlx::query("UPDATE task_phases SET state='planning',reason=NULL,updated_at=? WHERE phase_id=?").bind(&now).bind(&latest_id).execute(&mut *tx).await?;
                    } else {
                        let ordinal = latest.get::<i64, _>("ordinal") + 1;
                        if ordinal as usize >= MAX_TASK_PHASES {
                            return Err(AppError::Conflict("task_phase_limit_reached".into()));
                        }
                        let process_json: Option<String> = latest.get("process_snapshot_json");
                        let catalog_json: Option<String> = latest.get("catalog_snapshot_json");
                        insert_phase_snapshots(
                            &mut tx,
                            owner,
                            id,
                            ordinal,
                            process_json.as_deref(),
                            catalog_json.as_deref(),
                            &now,
                        )
                        .await?;
                    }
                    sqlx::query("UPDATE tasks SET state='planning',reason=NULL,version=version+1,updated_at=? WHERE owner_id=? AND task_id=? AND version=?")
                        .bind(&now).bind(owner).bind(id).bind(request.expected_version as i64).execute(&mut *tx).await?;
                }
            }
            _ => unreachable!(),
        }
        sqlx::query("INSERT INTO task_command_receipts(owner_id,task_id,command_id,operation,payload_digest,response_json,created_at) VALUES(?,?,?,?,?,'{}',?)")
            .bind(owner).bind(id).bind(&request.command_id).bind(action).bind(&digest).bind(&now).execute(&mut *tx).await?;
        tx.commit().await?;
        let mut task = self.get_task(owner, caller, id).await?;
        task["replayed"] = json!(false);
        Ok(task)
    }

    async fn ensure_task_project(
        &self,
        owner: &str,
        id: &str,
        project: Option<&str>,
    ) -> Result<()> {
        let found: Option<String> = sqlx::query_scalar(
            "SELECT project_id FROM tasks WHERE owner_id=? AND task_id=? AND deleted_at IS NULL",
        )
        .bind(owner)
        .bind(id)
        .fetch_optional(self.store.pool())
        .await?;
        match (found.as_deref(), project) {
            (None, _) => Err(AppError::NotFound("Task".into())),
            (Some(found), Some(expected)) if found != expected => Err(AppError::Validation(
                "Task belongs to a different Project".into(),
            )),
            _ => Ok(()),
        }
    }
}

fn parse_task_arguments<T: serde::de::DeserializeOwned>(arguments: Value) -> Result<T> {
    serde_json::from_value(arguments)
        .map_err(|error| AppError::Validation(format!("Invalid Task arguments: {error}")))
}

fn task_summary(task: &Value) -> Value {
    let mut summary = json!({"id":task["id"], "title":task["title"], "state":task["state"], "version":task["version"]});
    if let Some(replayed) = task.get("replayed") {
        summary["replayed"] = replayed.clone();
    }
    summary
}

async fn apply_task_update(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    id: &str,
    input: &TaskInput,
    digest: &str,
) -> Result<()> {
    validate_project_and_process(
        tx,
        owner,
        &input.project_id,
        input.preferred_process_id.as_deref(),
    )
    .await?;
    let version = input.expected_version as i64 + 1;
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query("UPDATE tasks SET version=?,title=?,request=?,criteria_json=?,project_id=?,preferred_process_id=?,workflow_selection=?,updated_at=? WHERE owner_id=? AND task_id=? AND version=? AND state='draft'")
        .bind(version).bind(&input.title).bind(&input.request)
        .bind(serde_json::to_string(&input.criteria).map_err(|_| AppError::Validation("invalid Task criteria".into()))?)
        .bind(&input.project_id).bind(&input.preferred_process_id).bind(&input.workflow_selection).bind(&now).bind(owner).bind(id).bind(input.expected_version as i64)
        .execute(&mut **tx).await?;
    sqlx::query("INSERT INTO task_command_receipts(owner_id,task_id,command_id,operation,payload_digest,response_json,created_at) VALUES(?,?,?,'update',?,'{}',?)")
        .bind(owner).bind(id).bind(&input.command_id).bind(digest).bind(&now).execute(&mut **tx).await?;
    Ok(())
}

async fn apply_task_delete(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    id: &str,
    row: &sqlx::sqlite::SqliteRow,
    expected_version: u64,
) -> Result<()> {
    check_version(row, expected_version)?;
    let state: String = row.get("state");
    if !matches!(
        state.as_str(),
        "draft" | "needs_attention" | "completed" | "cancelled"
    ) {
        return Err(AppError::Conflict("task_not_deletable".into()));
    }
    let unsettled: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM task_planner_calls WHERE owner_id=? AND task_id=? AND state='planning' \
         UNION ALL SELECT 1 FROM task_preparation_calls WHERE owner_id=? AND task_id=? AND state='planning' \
         UNION ALL SELECT 1 FROM task_script_plans s JOIN task_phases p ON p.phase_id=s.phase_id WHERE p.owner_id=? AND p.task_id=? AND s.state='planning' \
         UNION ALL SELECT 1 FROM (SELECT owner_id,task_id,workflow_id FROM task_phases UNION SELECT owner_id,task_id,workflow_id FROM task_script_batches) p \
         LEFT JOIN works w ON w.owner_id=p.owner_id AND w.work_id=p.workflow_id \
         WHERE p.owner_id=? AND p.task_id=? AND p.workflow_id IS NOT NULL AND \
         (w.work_id IS NULL OR w.reason='deleted' OR w.state NOT IN ('completed','failed','cancelled') OR \
         EXISTS(SELECT 1 FROM workflow_attempts a WHERE a.owner_id=p.owner_id AND a.work_id=p.workflow_id AND a.status IN ('running','unknown'))))",
    )
    .bind(owner).bind(id).bind(owner).bind(id).bind(owner).bind(id).bind(owner).bind(id)
    .fetch_one(&mut **tx).await?;
    if unsettled {
        return Err(AppError::Conflict("task_work_unsettled".into()));
    }
    sqlx::query("UPDATE tasks SET deleted_at=?,version=version+1 WHERE owner_id=? AND task_id=? AND version=? AND deleted_at IS NULL")
        .bind(chrono::Utc::now().to_rfc3339()).bind(owner).bind(id).bind(expected_version as i64)
        .execute(&mut **tx).await?;
    Ok(())
}

pub(super) async fn validate_project_and_process(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    project: &str,
    preferred: Option<&str>,
) -> Result<()> {
    let path: Option<String> = sqlx::query_scalar("SELECT path FROM projects WHERE id=?")
        .bind(project)
        .fetch_optional(&mut **tx)
        .await?;
    let path = path.ok_or_else(|| AppError::NotFound("Project".into()))?;
    let canonical = tokio::fs::canonicalize(&path).await.map_err(|_| {
        AppError::Validation(
            "Set an existing Project workspace path before creating a Task.".into(),
        )
    })?;
    if !tokio::fs::metadata(&canonical).await?.is_dir() {
        return Err(AppError::Validation(
            "Project workspace path must be a directory.".into(),
        ));
    }
    if let Some(id) = preferred {
        let process = process_snapshot(tx, owner, id).await?;
        if !process.enabled {
            return Err(AppError::Conflict("preferred_process_disabled".into()));
        }
    }
    Ok(())
}

pub(super) async fn process_catalog_snapshot(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
) -> Result<Vec<ProcessDefinition>> {
    super::process::process_catalog_in(tx, owner).await
}

async fn process_snapshot(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    id: &str,
) -> Result<ProcessDefinition> {
    super::process::process_catalog_in(tx, owner)
        .await?
        .into_iter()
        .find(|p| p.id == id)
        .ok_or_else(|| AppError::NotFound("Workflow process".into()))
}

async fn task_row<'a>(
    tx: &mut Transaction<'a, Sqlite>,
    owner: &str,
    id: &str,
) -> Result<sqlx::sqlite::SqliteRow> {
    sqlx::query("SELECT * FROM tasks WHERE owner_id=? AND task_id=? AND deleted_at IS NULL")
        .bind(owner)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| AppError::NotFound("Task".into()))
}

fn check_version(row: &sqlx::sqlite::SqliteRow, expected: u64) -> Result<()> {
    if row.get::<i64, _>("version") as u64 != expected {
        return Err(AppError::Conflict("version_conflict".into()));
    }
    Ok(())
}

fn check_version_state(
    row: &sqlx::sqlite::SqliteRow,
    expected: u64,
    states: &[&str],
) -> Result<()> {
    check_version(row, expected)?;
    let state: String = row.get("state");
    if !states.contains(&state.as_str()) {
        return Err(AppError::Conflict("task_not_draft".into()));
    }
    Ok(())
}

async fn receipt(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    task: &str,
    command: &str,
    operation: &str,
    digest: &str,
) -> Result<Option<Value>> {
    let rows = sqlx::query("SELECT task_id,payload_digest,response_json FROM task_command_receipts WHERE owner_id=? AND operation=? AND command_id=?")
        .bind(owner).bind(operation).bind(command).fetch_all(&mut **tx).await?;
    if rows.is_empty() {
        return Ok(None);
    }
    // Legacy identities were Task-scoped; replay them without admitting another target.
    let row = rows
        .iter()
        .find(|row| row.get::<String, _>("task_id") == task)
        .ok_or_else(|| AppError::Conflict("command_content_conflict".into()))?;
    if row.get::<String, _>("payload_digest") != digest {
        return Err(AppError::Conflict("command_content_conflict".into()));
    }
    serde_json::from_str(&row.get::<String, _>("response_json"))
        .map(Some)
        .map_err(|_| AppError::Agent("Stored Task receipt is invalid.".into()))
}

pub(super) async fn insert_phase(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    task: &str,
    ordinal: i64,
    process: Option<&ProcessDefinition>,
    catalog: &[ProcessDefinition],
    now: &str,
) -> Result<()> {
    let snapshot = process
        .map(serde_json::to_string)
        .transpose()
        .map_err(|_| AppError::Validation("invalid process snapshot".into()))?;
    let catalog = serde_json::to_string(catalog)
        .map_err(|_| AppError::Validation("invalid process catalog snapshot".into()))?;
    insert_phase_snapshots(
        tx,
        owner,
        task,
        ordinal,
        snapshot.as_deref(),
        Some(&catalog),
        now,
    )
    .await
}

async fn insert_phase_snapshots(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    task: &str,
    ordinal: i64,
    process_snapshot_json: Option<&str>,
    catalog_snapshot_json: Option<&str>,
    now: &str,
) -> Result<()> {
    if catalog_snapshot_json.is_none() {
        return Err(AppError::Conflict(
            "process_catalog_snapshot_missing".into(),
        ));
    }
    let phase_id = format!("phase_{}", uuid::Uuid::new_v4().simple());
    sqlx::query("INSERT INTO task_phases(phase_id,owner_id,task_id,ordinal,process_snapshot_json,catalog_snapshot_json,state,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?)")
        .bind(phase_id).bind(owner).bind(task).bind(ordinal).bind(process_snapshot_json).bind(catalog_snapshot_json).bind("planning").bind(now).bind(now)
        .execute(&mut **tx).await?;
    Ok(())
}

pub(super) async fn ensure_settled_task_children(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    task: &str,
) -> Result<()> {
    let unsettled: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM (SELECT owner_id,task_id,workflow_id FROM task_phases UNION SELECT owner_id,task_id,workflow_id FROM task_script_batches) p LEFT JOIN works w ON w.owner_id=p.owner_id AND w.work_id=p.workflow_id \
         WHERE p.owner_id=? AND p.task_id=? AND p.workflow_id IS NOT NULL AND \
         (w.work_id IS NULL OR w.reason='deleted' OR w.state NOT IN ('completed','failed') OR \
         EXISTS(SELECT 1 FROM workflow_attempts a WHERE a.owner_id=p.owner_id AND a.work_id=p.workflow_id AND a.status IN ('running','unknown'))))",
    ).bind(owner).bind(task).fetch_one(&mut **tx).await?;
    if unsettled {
        return Err(AppError::Conflict("child_recovery_required".into()));
    }
    Ok(())
}

async fn recover_settled_prior_children(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    task: &str,
    latest_phase_id: &str,
) -> Result<()> {
    let phases = sqlx::query(
        "SELECT phase_id,workflow_id FROM task_phases WHERE owner_id=? AND task_id=? AND phase_id<>? ORDER BY ordinal",
    )
    .bind(owner)
    .bind(task)
    .bind(latest_phase_id)
    .fetch_all(&mut **tx)
    .await?;
    for phase in phases {
        let phase_id: String = phase.get("phase_id");
        let workflow: Option<String> = phase.get("workflow_id");
        let Some(workflow) = workflow else { continue };
        let state: Option<String> = sqlx::query_scalar(
            "SELECT state FROM works WHERE owner_id=? AND work_id=? AND reason <> 'deleted' \
             AND NOT EXISTS(SELECT 1 FROM workflow_attempts WHERE owner_id=works.owner_id AND work_id=works.work_id AND status IN ('running','unknown'))",
        )
        .bind(owner)
        .bind(workflow)
        .fetch_optional(&mut **tx)
        .await?;
        if !matches!(state.as_deref(), Some("completed" | "failed")) {
            return Err(AppError::Conflict("child_recovery_required".into()));
        }
        if state.as_deref() == Some("completed") {
            sqlx::query("UPDATE task_phases SET state='completed',reason=NULL,updated_at=? WHERE owner_id=? AND phase_id=? AND state<>'completed'")
                .bind(chrono::Utc::now().to_rfc3339()).bind(owner).bind(phase_id).execute(&mut **tx).await?;
        }
    }
    Ok(())
}

/// Resolve only the caller's authenticated root run into a local user conversation.
pub(super) async fn task_origin(
    tx: &mut Transaction<'_, Sqlite>,
    caller: Option<&Caller>,
) -> Result<Option<String>> {
    let (run, claimed) = match caller {
        None => return Ok(sqlx::query_scalar(
            "SELECT id FROM conversations WHERE id='desktop' AND kind='user' AND owner_id='local'",
        )
        .fetch_optional(&mut **tx)
        .await?),
        Some(caller) if !caller.is_main() => return Ok(None),
        Some(caller) => (
            caller.root_run.as_deref().or(caller.run.as_deref()),
            caller
                .root_conversation
                .as_deref()
                .or(caller.conversation.as_deref()),
        ),
    };
    let Some(run) = run else {
        return Ok(None);
    };
    let Some(claimed) = claimed else {
        return Ok(None);
    };
    let project = caller.and_then(|caller| caller.project.as_deref());
    Ok(sqlx::query_scalar("SELECT c.id FROM runtime_runs r \
        LEFT JOIN runtime_run_projects p ON p.run_id=r.id AND r.source='project_main' AND p.agent_id='main' AND p.project_id=? \
        JOIN conversations c ON c.id=COALESCE(p.origin_conversation_id,r.conversation_id) \
        WHERE r.id=? AND r.state='running' AND r.abort_requested=0 AND c.id=? AND c.kind='user' AND c.owner_id='local' \
        AND (c.source IN ('desktop','mobile') OR (c.source='telegram' AND EXISTS( \
            SELECT 1 FROM telegram_updates u JOIN telegram_chat_bindings b ON b.bot_id=u.bot_id AND b.chat_id=u.chat_id AND b.user_id=u.user_id AND b.conversation_id=u.conversation_id \
            WHERE u.conversation_id=c.id AND u.chat_type='private' AND u.chat_id=u.user_id AND (u.run_id IN (r.id,p.root_run_id) OR (u.run_id IS NULL AND r.session_id='telegram:'||u.bot_id||':'||u.update_id)))))")
        .bind(project).bind(run).bind(claimed).fetch_optional(&mut **tx).await?)
}

/// Store one message and notification for each meaningful Task state transition.
pub(super) async fn publish_task_outcome(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    task: &str,
    state: &str,
    detail: &str,
    now: &str,
) -> Result<()> {
    let row = sqlx::query(
        "SELECT origin_conversation_id,title,version FROM tasks WHERE owner_id=? AND task_id=?",
    )
    .bind(owner)
    .bind(task)
    .fetch_one(&mut **tx)
    .await?;
    let Some(conversation) = row.get::<Option<String>, _>("origin_conversation_id") else {
        return Ok(());
    };
    let id = if state == "needs_attention" {
        format!("task-attention-{task}-{}", row.get::<i64, _>("version"))
    } else {
        format!("task-result-{task}")
    };
    let title: String = row.get("title");
    let status = match state {
        "completed" => "completed",
        "cancelled" => "was cancelled",
        "needs_attention" => "needs attention",
        _ => return Err(AppError::Validation("invalid Task outcome".into())),
    };
    let content = format!("Task {title} {status}.\n\n{detail}");
    sqlx::query("INSERT OR IGNORE INTO messages(id,conversation_id,role,content,created_at) VALUES(?,?,'assistant',?,?)")
        .bind(&id).bind(&conversation).bind(&content).bind(now).execute(&mut **tx).await?;
    rushdino_common::user_notifications::record_outcome(tx, &id).await?;
    sqlx::query("UPDATE conversations SET updated_at=? WHERE id=?")
        .bind(now)
        .bind(conversation)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

#[cfg(test)]
#[path = "task_tests.rs"]
mod tests;
