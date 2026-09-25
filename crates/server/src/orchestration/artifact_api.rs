//! Owner-authorized immutable candidate reads. Opaque IDs never become arbitrary paths.
use super::{candidate_workspace, probe_api::owner, AuthenticatedOperator, PilotApiError};
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Extension, Json,
};
use serde_json::Value;
pub async fn work_artifact(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Path((work, id)): Path<(String, String)>,
) -> Result<Json<Value>, PilotApiError> {
    let service = &state.orchestration;
    let owner = owner(service, principal)?;
    let digest = service
        .store
        .candidate_digest(&owner, &work, &id)
        .await?
        .ok_or_else(|| {
            PilotApiError::new(
                StatusCode::NOT_FOUND,
                "artifact_not_found",
                "Work artifact not found.",
            )
        })?;
    let manifest = candidate_workspace::read(&service.candidate_root, &id, &digest)
        .await
        .map_err(|error| {
            PilotApiError::new(
                StatusCode::CONFLICT,
                error.code(),
                "The immutable candidate is missing or corrupt.",
            )
        })?;
    if manifest.context.owner_id != owner || manifest.context.work_id != work {
        return Err(PilotApiError::new(
            StatusCode::CONFLICT,
            "candidate_identity_conflict",
            "Candidate identity does not match its registration.",
        ));
    }
    Ok(Json(serde_json::to_value(manifest).map_err(|_| {
        PilotApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "artifact_unavailable",
            "Candidate encoding failed.",
        )
    })?))
}
