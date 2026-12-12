use axum::{
    extract::{Path, State},
    Extension, Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use rushdino_agent::{InputRequestResult, InputRequestStatus};
use rushdino_common::{AppError, Result};

use crate::{request_auth::AuthenticatedDevice, state::AppState};

#[derive(Deserialize)]
pub struct ComputerClaim {
    claim: String,
}

#[derive(Serialize)]
pub struct ComputerClaimResponse {
    computer: rushdino_agent::ClientTask,
}

pub async fn claim_input_request(
    State(state): State<AppState>,
    Path(request_id): Path<String>,
    caller: Option<Extension<AuthenticatedDevice>>,
    Json(body): Json<ComputerClaim>,
) -> Result<Json<ComputerClaimResponse>> {
    let claim = uuid::Uuid::parse_str(&body.claim)
        .ok()
        .filter(|id| id.get_version_num() == 4)
        .ok_or_else(|| AppError::Validation("claim must be a UUID v4".to_owned()))?;
    let device = caller.map(|Extension(AuthenticatedDevice(id))| id);
    let computer = state
        .input_gate
        .claim_computer(&request_id, claim, device)?;
    Ok(Json(ComputerClaimResponse { computer }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InputRequestDecision {
    pub status: InputRequestStatus,
    #[serde(default)]
    pub values: Option<Value>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputRequestResponse {
    pub request_id: String,
    pub status: InputRequestStatus,
}

#[derive(Debug, Serialize)]
pub struct InputRequestList {
    pub items: Vec<rushdino_agent::InputRequest>,
}

/// `GET /api/input-requests`: the questions waiting for the user, across conversations.
pub async fn list_input_requests(State(state): State<AppState>) -> Json<InputRequestList> {
    Json(InputRequestList {
        items: state.input_gate.list_pending(),
    })
}

pub async fn resolve_input_request(
    State(state): State<AppState>,
    Path(request_id): Path<String>,
    Json(body): Json<InputRequestDecision>,
) -> Result<Json<InputRequestResponse>> {
    let result = match body.status {
        InputRequestStatus::Submitted => {
            let values = body.values.ok_or_else(|| {
                AppError::Validation("submitted input request requires values".to_owned())
            })?;
            InputRequestResult::submitted(values)
        }
        InputRequestStatus::Cancelled => {
            if body.values.is_some() {
                return Err(AppError::Validation(
                    "cancelled input request must not include values".to_owned(),
                ));
            }
            InputRequestResult::cancelled()
        }
    };

    let request = state.input_gate.resolve(&request_id, result.clone())?;

    let _ = state
        .runtime_logs
        .insert(
            "info",
            "input_request",
            "input request resolved",
            Some(json!({
                "requestId": request_id.clone(),
                "runId": request.run_id,
                "conversationId": request.conversation_id,
                "status": result.status,
            })),
        )
        .await;

    Ok(Json(InputRequestResponse {
        request_id,
        status: result.status,
    }))
}
