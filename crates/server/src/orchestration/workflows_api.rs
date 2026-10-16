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
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct DeleteWorkflowRequest {
    expected_version: u64,
}

pub(crate) async fn list(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Query(query): Query<WorkflowListQuery>,
) -> Result<Json<Value>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    Ok(Json(
        state
            .orchestration
            .store
            .graph_list_filtered(
                &owner,
                None,
                query.project_id.as_deref(),
                query.agent_id.as_deref(),
            )
            .await?,
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct WorkflowListQuery {
    project_id: Option<String>,
    agent_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CreateWorkflowRequest {
    command_id: String,
    expected_version: u64,
    project_id: String,
    graph: rushdino_common::orchestration::WorkflowGraph,
    #[serde(default)]
    budget_usd: Option<f64>,
}

pub(crate) async fn create(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Json(request): Json<CreateWorkflowRequest>,
) -> Result<Json<Value>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    if request.command_id.trim().is_empty() || request.command_id.len() > 128 {
        return Err(PilotApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_command_id",
            "commandId must contain 1 to 128 bytes.",
        ));
    }
    if state.orchestration.graph_ownership.is_none() {
        return Err(PilotApiError::new(
            StatusCode::CONFLICT,
            "dispatcher_owned_elsewhere",
            "Workflow dispatcher is owned by another server.",
        ));
    }
    let digest = rushdino_common::orchestration::command_digest(
        "operator_workflow",
        &(&owner, &request.command_id),
    )
    .map_err(|_| {
        PilotApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_command_id",
            "Invalid command identity.",
        )
    })?;
    let work = format!("work_{}", &digest[..32]);
    let conversation = desktop_conversation(&state).await?;
    let command = GraphCommand {
        budget_usd: request.budget_usd,
        action: GraphAction::Create,
        command_id: request.command_id,
        expected_version: request.expected_version,
        graph: Some(request.graph),
        reason: None,
    };
    let result = state
        .orchestration
        .create_project_graph(
            &work,
            &command,
            &conversation,
            None,
            &request.project_id,
            None,
        )
        .await
        .map_err(|error| match error {
            rushdino_common::AppError::Conflict(code) => {
                PilotApiError::new(StatusCode::CONFLICT, &code, "Workflow command conflict.")
            }
            other => PilotApiError::Application(other),
        })?;
    Ok(Json(result))
}

pub(crate) async fn get(
    Path(id): Path<String>,
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
) -> Result<Json<Value>, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    let mut detail = state.orchestration.store.graph_get(&owner, &id).await?;
    let bindings=sqlx::query_as::<_,(String,String,Option<String>,String,String)>("SELECT attempt_id,stage,execution_id,state,task_id FROM workflow_script_bindings WHERE owner_id=? AND work_id=? ORDER BY created_at").bind(&owner).bind(&id).fetch_all(state.orchestration.store.pool()).await.map_err(rushdino_common::AppError::from)?;
    if let Some(attempts) = detail["attempts"].as_array_mut() {
        for attempt in attempts {
            let refs: Vec<_> = bindings
                .iter()
                .filter(|b| attempt["attemptId"] == b.0 || attempt["id"] == b.0)
                .map(|b| serde_json::json!({"stage":b.1,"executionId":b.2,"state":b.3,"commandTaskId":b.4}))
                .collect();
            attempt["scriptExecutions"] = serde_json::json!(refs);
        }
    }
    if let Some(engine) = state.runtime.engine_opt() {
        let epoch_id = engine
            .workflow_run_epoch_id(&id)
            .await
            .map_err(PilotApiError::Application)?;
        detail["epochId"] = serde_json::json!(epoch_id);
    }
    Ok(Json(detail))
}

pub(crate) async fn delete(
    Path(id): Path<String>,
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Json(request): Json<DeleteWorkflowRequest>,
) -> Result<StatusCode, PilotApiError> {
    let owner = state.orchestration.owner(principal)?;
    if state.orchestration.graph_ownership.is_none() {
        return Err(PilotApiError::new(
            StatusCode::CONFLICT,
            "dispatcher_owned_elsewhere",
            "Workflow dispatcher is owned by another server.",
        ));
    }
    state
        .orchestration
        .store
        .graph_delete(&owner, &id, request.expected_version)
        .await?;
    Ok(StatusCode::NO_CONTENT)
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
    if command.action == GraphAction::Revise {
        if let Some(graph) = command.graph.as_ref() {
            state.orchestration.validate_graph_agents(graph)?;
            let project: Option<String> = sqlx::query_scalar(
                "SELECT p.project_id FROM work_project_context p \
                 JOIN works w ON w.work_id=p.work_id WHERE p.work_id=? AND w.owner_id=? AND w.reason <> 'deleted'",
            )
            .bind(&id)
            .bind(&owner)
            .fetch_optional(state.pool().as_ref())
            .await
            .map_err(|error| PilotApiError::Application(error.into()))?
            .flatten();
            if let Some(project) = project {
                super::workflow_specs::admit_for_project(
                    &state.orchestration.specs(),
                    &project,
                    graph,
                )
                .await
                .map_err(PilotApiError::Application)?;
            } else {
                let conversation: Option<String> = sqlx::query_scalar(
                    "SELECT conversation_id FROM works WHERE work_id=? AND owner_id=? AND reason <> 'deleted'",
                )
                .bind(&id)
                .bind(&owner)
                .fetch_optional(state.pool().as_ref())
                .await
                .map_err(|error| PilotApiError::Application(error.into()))?
                .flatten();
                if let Some(conversation) = conversation {
                    let inferred = super::workflow_specs::admit(
                        state.pool().as_ref(),
                        &state.orchestration.specs(),
                        &conversation,
                        graph,
                    )
                    .await
                    .map_err(PilotApiError::Application)?;
                    if !graph.specs.is_empty() && inferred.is_some() {
                        return Err(PilotApiError::Application(
                            rushdino_common::AppError::Validation(
                                "revising a Workflow cannot change its Project binding".into(),
                            ),
                        ));
                    }
                }
            }
        }
    }
    let epoch = state
        .orchestration
        .admission_epoch(command.action, &id)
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
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM projects WHERE id=?)")
        .bind(project_id)
        .fetch_one(state.pool().as_ref())
        .await
        .map_err(|error| PilotApiError::Application(error.into()))?;
    if !exists {
        return Err(PilotApiError::new(
            StatusCode::NOT_FOUND,
            "project_not_found",
            "The requested Project does not exist.",
        ));
    }
    Ok(WorkflowTemplateScope::Project {
        project_id: project_id.to_owned(),
        agent_id: "main".to_owned(),
    })
}

async fn desktop_conversation(state: &AppState) -> Result<String, PilotApiError> {
    if let Some(engine) = state.engine_opt() {
        return engine
            .ensure_app_conversations()
            .await
            .map(|c| c.id)
            .map_err(PilotApiError::Application);
    }
    let id = rushdino_common::models::DESKTOP_CONVERSATION_ID;
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM conversations WHERE id=?)")
        .bind(id)
        .fetch_one(state.orchestration.store.pool())
        .await
        .map_err(rushdino_common::AppError::from)?;
    if exists {
        Ok(id.to_owned())
    } else {
        Err(PilotApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "runtime_unavailable",
            "The desktop conversation is unavailable.",
        ))
    }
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
