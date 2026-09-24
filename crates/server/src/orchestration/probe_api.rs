//! Signed connection inspection and classified probe commands.
use super::{connections, AuthenticatedOperator, OrchestrationService, PilotApiError};
use crate::state::AppState;
use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::StatusCode,
    Extension, Json,
};
use rushdino_common::orchestration::{parse_probe, ProbeTask};
use serde::Deserialize;
use serde_json::Value;
pub(super) fn owner(
    service: &OrchestrationService,
    principal: Option<Extension<AuthenticatedOperator>>,
) -> Result<String, PilotApiError> {
    service.authorize(principal.as_ref().map(|p| &p.0))?;
    principal
        .map(|p| p.0.id)
        .ok_or_else(|| connections::error("operator_auth_required"))
}
fn planner() -> ProbeTask {
    ProbeTask::Planner
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectionQuery {
    work_id: Option<String>,
    #[serde(default = "planner")]
    task: ProbeTask,
}
pub async fn get_connections(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    q: Result<Query<ConnectionQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Json<Value>, PilotApiError> {
    let owner = owner(&state.orchestration, principal)?;
    let Query(q) = q.map_err(|_| connections::error("invalid_connection_query"))?;
    Ok(Json(
        state
            .orchestration
            .connection_report(&owner, q.work_id.as_deref(), q.task)
            .await?,
    ))
}
pub async fn probe_connection(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<(StatusCode, Json<Value>), PilotApiError> {
    let owner = owner(&state.orchestration, principal)?;
    let command = parse_probe(&body).map_err(|_| {
        PilotApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_probe_envelope",
            "Invalid classified probe envelope.",
        )
    })?;
    let response = state
        .orchestration
        .clone()
        .submit_probe(&owner, &id, command)
        .await?;
    Ok((
        if response["replayed"] == true {
            StatusCode::OK
        } else {
            StatusCode::ACCEPTED
        },
        Json(response),
    ))
}
