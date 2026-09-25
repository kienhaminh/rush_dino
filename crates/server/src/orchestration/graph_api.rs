//! Authenticated desktop/repair control over the same Work commands as the tool.
use super::{
    work_store::graph::{GraphAction, GraphCommand},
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
    let owner = super::probe_api::owner(&state.orchestration, principal)?;
    Ok(Json(
        state.orchestration.store.graph_list(&owner, None).await?,
    ))
}

pub(crate) async fn get(
    Path(id): Path<String>,
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
) -> Result<Json<Value>, PilotApiError> {
    let owner = super::probe_api::owner(&state.orchestration, principal)?;
    Ok(Json(
        state.orchestration.store.graph_get(&owner, &id).await?,
    ))
}

pub(crate) async fn command(
    Path(id): Path<String>,
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Json(command): Json<GraphCommand>,
) -> Result<Json<Value>, PilotApiError> {
    let owner = super::probe_api::owner(&state.orchestration, principal)?;
    if command.action == GraphAction::Create {
        return Err(PilotApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "create_through_chat",
            "Create workflows through chat with work.",
        ));
    }
    if state.orchestration.graph_ownership.is_none() {
        return Err(PilotApiError::new(
            StatusCode::CONFLICT,
            "dispatcher_owned_elsewhere",
            "Workflow dispatcher is owned by another server.",
        ));
    }
    Ok(Json(
        state
            .orchestration
            .store
            .graph_command(&owner, &id, &command, None)
            .await?,
    ))
}
