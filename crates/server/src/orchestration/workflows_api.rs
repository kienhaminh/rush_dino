//! Authenticated desktop/repair control over the same Workflow commands as the tool.
use super::{
    workflow_store::graph::{GraphAction, GraphCommand},
    AuthenticatedOperator, PilotApiError,
};
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Extension, Json,
};
use serde_json::Value;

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
