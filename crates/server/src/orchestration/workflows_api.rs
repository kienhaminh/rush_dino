//! Authenticated HTTP control over Workflows and their templates; the rules live in
//! `workflow_operations`.
use super::{
    workflow_operations::{NewWorkflow, OperationError, Refusal},
    workflow_store::graph::GraphCommand,
    AuthenticatedOperator, PilotApiError,
};
use crate::state::AppState;
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    Extension, Json,
};
use serde::Deserialize;
use serde_json::Value;

impl From<OperationError> for PilotApiError {
    fn from(error: OperationError) -> Self {
        match error {
            OperationError::Store(error) => error.into(),
            OperationError::Refused {
                kind,
                code,
                message,
            } => {
                let status = match kind {
                    Refusal::Invalid => StatusCode::UNPROCESSABLE_ENTITY,
                    Refusal::Conflict => StatusCode::CONFLICT,
                    Refusal::NotFound => StatusCode::NOT_FOUND,
                    Refusal::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
                };
                PilotApiError::new(status, code, message)
            }
            OperationError::App(error) => PilotApiError::Application(error),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct DeleteWorkflowRequest {
    expected_version: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct WorkflowListQuery {
    project_id: Option<String>,
    agent_id: Option<String>,
}

pub(crate) async fn list(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    headers: HeaderMap,
    Query(query): Query<WorkflowListQuery>,
) -> Result<Json<Value>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    let caller = crate::routes::caller(&headers);
    Ok(Json(
        state
            .orchestration
            .workflow_list(
                &owner,
                caller.as_ref(),
                query.project_id.as_deref(),
                query.agent_id.as_deref(),
            )
            .await?,
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CreateWorkflowRequest {
    command_id: String,
    expected_version: u64,
    project_id: String,
    graph: rushdino_common::orchestration::WorkflowGraph,
}

pub(crate) async fn create(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    headers: HeaderMap,
    Json(request): Json<CreateWorkflowRequest>,
) -> Result<Json<Value>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    let caller = crate::routes::caller(&headers);
    let request = NewWorkflow {
        command_id: request.command_id,
        expected_version: request.expected_version,
        project_id: request.project_id,
        graph: request.graph,
    };
    let result = state
        .orchestration
        .workflow_create(&owner, caller.as_ref(), request)
        .await
        .map_err(|error| match error {
            OperationError::App(rushdino_common::AppError::Conflict(code)) => {
                PilotApiError::new(StatusCode::CONFLICT, &code, "Workflow command conflict.")
            }
            other => other.into(),
        })?;
    Ok(Json(result))
}

pub(crate) async fn get(
    Path(id): Path<String>,
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    headers: HeaderMap,
) -> Result<Json<Value>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    let caller = crate::routes::caller(&headers);
    Ok(Json(
        state
            .orchestration
            .workflow_get(&owner, caller.as_ref(), &id)
            .await?,
    ))
}

pub(crate) async fn delete(
    Path(id): Path<String>,
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    headers: HeaderMap,
    Json(request): Json<DeleteWorkflowRequest>,
) -> Result<StatusCode, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    let caller = crate::routes::caller(&headers);
    state
        .orchestration
        .workflow_delete(&owner, caller.as_ref(), &id, request.expected_version)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn command(
    Path(id): Path<String>,
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    headers: HeaderMap,
    Json(command): Json<GraphCommand>,
) -> Result<Json<Value>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    let caller = crate::routes::caller(&headers);
    Ok(Json(
        state
            .orchestration
            .workflow_command(&owner, caller.as_ref(), &id, &command)
            .await?,
    ))
}

pub(crate) async fn nodes(
    Path(id): Path<String>,
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    headers: HeaderMap,
) -> Result<Json<Value>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    let caller = crate::routes::caller(&headers);
    Ok(Json(
        state
            .orchestration
            .workflow_nodes(&owner, caller.as_ref(), &id)
            .await?,
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PageQuery {
    cursor: Option<u64>,
    limit: Option<u64>,
}

pub(crate) async fn node_attempts(
    Path((id, node)): Path<(String, String)>,
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    headers: HeaderMap,
    Query(page): Query<PageQuery>,
) -> Result<Json<Value>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    let caller = crate::routes::caller(&headers);
    Ok(Json(
        state
            .orchestration
            .workflow_node_attempts(&owner, caller.as_ref(), &id, &node, page.limit)
            .await?,
    ))
}

pub(crate) async fn events(
    Path(id): Path<String>,
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    headers: HeaderMap,
    Query(page): Query<PageQuery>,
) -> Result<Json<Value>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    let caller = crate::routes::caller(&headers);
    Ok(Json(
        state
            .orchestration
            .workflow_events(&owner, caller.as_ref(), &id, page.cursor, page.limit)
            .await?,
    ))
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkflowTemplateListQuery {
    project_id: Option<String>,
}

/// Lists templates in the operator's or the selected Project's scope.
pub(crate) async fn templates_list(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    headers: HeaderMap,
    Query(query): Query<WorkflowTemplateListQuery>,
) -> Result<Json<Value>, PilotApiError> {
    state.orchestration.owner(principal)?;
    let caller = crate::routes::caller(&headers);
    Ok(Json(
        state
            .orchestration
            .workflow_templates(caller.as_ref(), query.project_id.as_deref())
            .await?,
    ))
}

/// Saves, reads, or runs a template.
pub(crate) async fn template_command(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    headers: HeaderMap,
    Json(mut body): Json<Value>,
) -> Result<Json<Value>, PilotApiError> {
    state.orchestration.owner(principal)?;
    let object = body.as_object_mut().ok_or_else(|| {
        PilotApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_template_command",
            "The template command body must be an object.",
        )
    })?;
    let command_id = object
        .remove("commandId")
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default();
    let project_id = match object.remove("projectId") {
        Some(Value::String(project_id)) => Some(project_id),
        Some(_) => {
            return Err(PilotApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_project_id",
                "projectId must be a non-empty Project ID string.",
            ));
        }
        None => None,
    };
    let caller = crate::routes::caller(&headers);
    Ok(Json(
        state
            .orchestration
            .workflow_template_command(caller.as_ref(), &command_id, project_id.as_deref(), body)
            .await?,
    ))
}
