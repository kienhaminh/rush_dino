//! Authenticated desktop/repair control over the same Workflow commands as the tool.
use super::{
    workflow_store::graph::{GraphAction, GraphCommand},
    workflow_templates::WorkflowTemplateScope,
    AuthenticatedOperator, PilotApiError,
};
use crate::state::AppState;
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    Extension, Json,
};
use serde_json::Value;
use sqlx::Row;

pub(crate) async fn list(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
) -> Result<Json<Value>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    Ok(Json(
        state.orchestration.store.graph_list(&owner, None).await?,
    ))
}

pub(crate) async fn get(
    Path(id): Path<String>,
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
) -> Result<Json<Value>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    let mut detail = state.orchestration.store.graph_get(&owner, &id).await?;
    if let Some(engine) = state.runtime.engine_opt() {
        let epoch_id = engine
            .workflow_run_epoch_id(&id)
            .await
            .map_err(PilotApiError::Application)?;
        detail["epochId"] = serde_json::json!(epoch_id);
    }
    Ok(Json(detail))
}

pub(crate) async fn command(
    Path(id): Path<String>,
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Json(command): Json<GraphCommand>,
) -> Result<Json<Value>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    if command.action == GraphAction::Create {
        return Err(PilotApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "create_through_chat",
            "Create workflows through chat with the workflow tool.",
        ));
    }
    if command.reason.is_some() {
        return Err(PilotApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "system_pause_reason",
            "Pause reasons other than paused are set by the system.",
        ));
    }
    if state.orchestration.graph_ownership.is_none() {
        return Err(PilotApiError::new(
            StatusCode::CONFLICT,
            "dispatcher_owned_elsewhere",
            "Workflow dispatcher is owned by another server.",
        ));
    }
    let epoch = state
        .orchestration
        .admission_epoch(command.action)
        .await
        .map_err(PilotApiError::Application)?;
    Ok(Json(
        state
            .orchestration
            .store
            .graph_command(&owner, &id, &command, None, epoch.as_deref())
            .await?,
    ))
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkflowTemplateListQuery {
    project_id: Option<String>,
}

/// Lists templates in the authenticated operator or selected Project scope.
pub(crate) async fn templates_list(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Query(query): Query<WorkflowTemplateListQuery>,
) -> Result<Json<Value>, PilotApiError> {
    state.orchestration.owner(principal)?;
    let scope = template_scope(&state, query.project_id.as_deref()).await?;
    let conversation = desktop_conversation(&state).await?;
    let result = state
        .orchestration
        .workflow_template_tool(
            template_context(&conversation, "list"),
            scope,
            serde_json::json!({"action": "template_list"}),
        )
        .await
        .map_err(PilotApiError::Application)?;
    Ok(Json(result))
}

/// Saves, reads, or Runs a template through the same scoped service used by the tool.
pub(crate) async fn template_command(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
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
    if command_id.trim().is_empty() || command_id.len() > 128 {
        return Err(PilotApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_command_id",
            "commandId must be a non-empty string of at most 128 bytes.",
        ));
    }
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
    let scope = template_scope(&state, project_id.as_deref()).await?;
    let args = body;
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !matches!(
        action,
        "template_save" | "template_list" | "template_get" | "template_run"
    ) {
        return Err(PilotApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_template_action",
            "Only template actions are accepted at this endpoint.",
        ));
    }
    let conversation = desktop_conversation(&state).await?;
    let context = template_context(&conversation, &command_id);
    let result = state
        .orchestration
        .workflow_template_tool(context, scope, args)
        .await
        .map_err(PilotApiError::Application)?;
    Ok(Json(result))
}

async fn template_scope(
    state: &AppState,
    project_id: Option<&str>,
) -> Result<WorkflowTemplateScope, PilotApiError> {
    let Some(project_id) = project_id else {
        return Ok(WorkflowTemplateScope::Operator);
    };
    if project_id.trim().is_empty() {
        return Err(PilotApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_project_id",
            "projectId must be a non-empty Project ID.",
        ));
    }
    let row = sqlx::query(
        "SELECT m.agent_id,m.state FROM project_pm m JOIN projects p ON p.id=m.project_id WHERE p.id=?",
    )
    .bind(project_id)
    .fetch_optional(state.pool().as_ref())
    .await
    .map_err(|error| PilotApiError::Application(error.into()))?
    .ok_or_else(|| {
        PilotApiError::new(
            StatusCode::NOT_FOUND,
            "project_pm_not_found",
            "The Project has no assigned PM.",
        )
    })?;
    let agent_id: String = row.get("agent_id");
    let pm_state: String = row.get("state");
    if !matches!(pm_state.as_str(), "initializing" | "ready") {
        return Err(PilotApiError::new(
            StatusCode::CONFLICT,
            "project_pm_unavailable",
            "The assigned Project PM is not ready to use Workflow templates.",
        ));
    }
    Ok(WorkflowTemplateScope::Project {
        project_id: project_id.to_owned(),
        agent_id,
    })
}

async fn desktop_conversation(state: &AppState) -> Result<String, PilotApiError> {
    let engine = state.engine_opt().ok_or_else(|| {
        PilotApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "runtime_unavailable",
            "The desktop conversation is unavailable.",
        )
    })?;
    engine
        .ensure_app_conversations()
        .await
        .map(|conversation| conversation.id)
        .map_err(PilotApiError::Application)
}

fn template_context(
    conversation_id: &str,
    command_id: &str,
) -> rushdino_agent::WorkflowToolContext {
    rushdino_agent::WorkflowToolContext {
        conversation_id: conversation_id.to_owned(),
        run_id: format!("operator-template-{command_id}"),
        tool_call_id: command_id.to_owned(),
    }
}
