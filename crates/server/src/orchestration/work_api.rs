//! Signed public Work commands and owner-scoped durable reads.
use super::{work_store::StoreError, AuthenticatedOperator, PilotApiError};
use crate::state::AppState;
use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::StatusCode,
    Extension, Json,
};
use rushdino_common::orchestration::{canonical_digest, parse_create_work};
use serde::Deserialize;
use serde_json::Value;

type ApiResult<T> = Result<T, PilotApiError>;
fn owner(
    state: &AppState,
    principal: Option<Extension<AuthenticatedOperator>>,
) -> ApiResult<String> {
    state
        .orchestration
        .authorize(principal.as_ref().map(|p| &p.0))?;
    principal.map(|p| p.0.id).ok_or_else(|| {
        PilotApiError::new(
            StatusCode::UNAUTHORIZED,
            "operator_auth_required",
            "Sign the request with the current operator credential.",
        )
    })
}
fn missing() -> PilotApiError {
    PilotApiError::new(
        StatusCode::NOT_FOUND,
        "work_not_found",
        "Work or receipt not found.",
    )
}
impl From<StoreError> for PilotApiError {
    fn from(error: StoreError) -> Self {
        let code = error.code();
        let status = error.status();
        if status == StatusCode::SERVICE_UNAVAILABLE {
            tracing::error!(error=%error,"pilot persistence unavailable");
        }
        Self::new(
            status,
            code,
            "The Work operation could not be completed; inspect its error code before retrying.",
        )
    }
}

pub async fn create_work(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    body: Bytes,
) -> ApiResult<(StatusCode, Json<Value>)> {
    // Authentication always precedes receipt lookup, even on an exact replay.
    let owner = owner(&state, principal)?;
    let command = parse_create_work(&body).map_err(|_| {
        PilotApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_work_envelope",
            "Invalid Work fields, duplicate keys, types or size.",
        )
    })?;
    let digest = canonical_digest(&command).map_err(|_| {
        PilotApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_work_envelope",
            "Cannot canonicalize Work.",
        )
    })?;
    if let Some(response) = state
        .orchestration
        .store
        .lookup_replay(&owner, &command.work_id, &command.command_id, &digest)
        .await?
    {
        return Ok((StatusCode::OK, Json(response)));
    }
    let admission = state.orchestration.admit_policy(&command).await?;
    let response = state
        .orchestration
        .store
        .create_work(
            &owner,
            &command,
            &digest,
            &admission.snapshot,
            &admission.budget,
            &admission.base_commit,
        )
        .await?;
    let status = if response["replayed"] == true {
        StatusCode::OK
    } else {
        StatusCode::ACCEPTED
    };
    Ok((status, Json(response)))
}

pub async fn get_work(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(work_id): Path<String>,
) -> ApiResult<Json<Value>> {
    let owner = owner(&state, principal)?;
    if state.orchestration.execution_enabled {
        state
            .orchestration
            .store
            .expire_waiting_work(&owner, &work_id)
            .await?;
    }
    let mut snapshot = state
        .orchestration
        .store
        .get_work(&owner, &work_id)
        .await?
        .ok_or_else(missing)?;
    snapshot["planning"] = state
        .orchestration
        .store
        .planning_view(&owner, &work_id)
        .await?;
    snapshot["connections"] = state
        .orchestration
        .connection_report(
            &owner,
            Some(&work_id),
            rushdino_common::orchestration::ProbeTask::Planner,
        )
        .await?;
    Ok(Json(snapshot))
}
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventsQuery {
    #[serde(default)]
    after: u64,
    limit: Option<u32>,
}
pub async fn work_events(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(work_id): Path<String>,
    query: Result<Query<EventsQuery>, axum::extract::rejection::QueryRejection>,
) -> ApiResult<Json<Value>> {
    let owner = owner(&state, principal)?;
    let Query(query) = query.map_err(|_| {
        PilotApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_event_cursor",
            "Use a nonnegative after cursor and a limit from 1 to 200.",
        )
    })?;
    let limit = query.limit.unwrap_or(50);
    if query.after > i64::MAX as u64 || !(1..=200).contains(&limit) {
        return Err(PilotApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_event_cursor",
            "Use a nonnegative after cursor and a limit from 1 to 200.",
        ));
    }
    state
        .orchestration
        .store
        .list_events(&owner, &work_id, query.after, limit)
        .await?
        .map(Json)
        .ok_or_else(missing)
}
pub async fn work_receipt(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path((work_id, command_id)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    let owner = owner(&state, principal)?;
    state
        .orchestration
        .store
        .get_receipt(&owner, &work_id, &command_id)
        .await?
        .map(Json)
        .ok_or_else(missing)
}

/// Current immutable revision (full plan) plus the planning attempt history.
pub async fn work_plan(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path(work_id): Path<String>,
) -> ApiResult<Json<Value>> {
    let owner = owner(&state, principal)?;
    let store = &state.orchestration.store;
    store
        .get_work(&owner, &work_id)
        .await?
        .ok_or_else(missing)?;
    let planning = store.planning_view(&owner, &work_id).await?;
    let revision = store.current_revision(&owner, &work_id).await?;
    Ok(Json(serde_json::json!({
        "schemaVersion": 1,
        "workId": work_id,
        "revision": revision,
        "attempts": planning["attempts"],
    })))
}
