//! Desktop-only, challenge-bound pairing routes.
use axum::{extract::State, http::StatusCode, Extension, Json};
use rushdino_security::pairing::{CompleteOutcome, PairingError};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    operator::{AuthenticatedOperator, PilotApiError},
    state::AppState,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct StartPairRequest {
    device_name: String,
    challenge_hash: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct CompletePairRequest {
    request_id: String,
    request_secret: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct PairCodeRequest {
    code: String,
}

/// `POST /api/pair/start`: initiates a challenge-bound pairing request from RushDino Desktop.
pub async fn start(
    State(state): State<AppState>,
    Json(request): Json<StartPairRequest>,
) -> Result<Json<Value>, PilotApiError> {
    let started = state
        .pairing
        .start(&request.device_name, &request.challenge_hash)
        .map_err(map_pairing_error)?;
    tracing::info!(request_id = %started.request_id, "desktop pairing request started");
    Ok(Json(json!({
        "requestId": started.request_id,
        "code": started.code,
        "expiresInSecs": started.expires_in_secs,
    })))
}

/// `POST /api/pair/complete`: exchanges `request_secret` for the operator HMAC secret once approved.
pub async fn complete(
    State(state): State<AppState>,
    Json(request): Json<CompletePairRequest>,
) -> Result<(StatusCode, Json<Value>), PilotApiError> {
    let outcome = state
        .pairing
        .complete(&request.request_id, &request.request_secret)
        .map_err(map_pairing_error)?;
    match outcome {
        CompleteOutcome::Pending => Ok((
            StatusCode::ACCEPTED,
            Json(json!({
                "status": "pending",
            })),
        )),
        CompleteOutcome::Denied => Err(PilotApiError::new(
            StatusCode::FORBIDDEN,
            "pairing_denied",
            "Pairing request was denied.",
        )),
        CompleteOutcome::Approved { device_name } => {
            tracing::info!(device_name = %device_name, "desktop pairing completed");
            Ok((
                StatusCode::OK,
                Json(json!({
                    "status": "approved",
                    "apiSecret": hex::encode(&state.hmac_auth.secret),
                    "serverName": server_display_name(),
                    "version": env!("CARGO_PKG_VERSION"),
                })),
            ))
        }
    }
}

/// `GET /api/pair/requests`: lists pending desktop pairing requests for operator approval.
pub async fn list_requests(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
) -> Result<Json<Value>, PilotApiError> {
    state.operator.owner(principal)?;
    let requests: Vec<Value> = state
        .pairing
        .list_pending()
        .into_iter()
        .map(|entry| {
            json!({
                "requestId": entry.request_id,
                "code": entry.code,
                "deviceName": entry.device_name,
                "expiresInSecs": entry.expires_in_secs,
            })
        })
        .collect();
    Ok(Json(json!({ "requests": requests })))
}

/// `POST /api/pair/approve`: approves a pending desktop pairing code.
pub async fn approve(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Json(request): Json<PairCodeRequest>,
) -> Result<Json<Value>, PilotApiError> {
    state.operator.owner(principal)?;
    let decision = state
        .pairing
        .approve(&request.code)
        .map_err(map_pairing_error)?;
    tracing::info!(
        request_id = %decision.request_id,
        device_name = %decision.device_name,
        "desktop pairing approved"
    );
    Ok(Json(json!({
        "requestId": decision.request_id,
        "code": decision.code,
        "deviceName": decision.device_name,
        "status": "approved",
    })))
}

/// `POST /api/pair/deny`: denies a pending desktop pairing code.
pub async fn deny(
    State(state): State<AppState>,
    principal: Option<Extension<AuthenticatedOperator>>,
    Json(request): Json<PairCodeRequest>,
) -> Result<Json<Value>, PilotApiError> {
    state.operator.owner(principal)?;
    let decision = state
        .pairing
        .deny(&request.code)
        .map_err(map_pairing_error)?;
    tracing::info!(
        request_id = %decision.request_id,
        device_name = %decision.device_name,
        "desktop pairing denied"
    );
    Ok(Json(json!({
        "requestId": decision.request_id,
        "code": decision.code,
        "deviceName": decision.device_name,
        "status": "denied",
    })))
}

fn map_pairing_error(error: PairingError) -> PilotApiError {
    match error {
        PairingError::InvalidDeviceName => {
            PilotApiError::new(StatusCode::BAD_REQUEST, "invalid_device_name", &error.to_string())
        }
        PairingError::InvalidChallengeHash => PilotApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_challenge_hash",
            &error.to_string(),
        ),
        PairingError::TooManyPending => {
            PilotApiError::new(StatusCode::TOO_MANY_REQUESTS, "pairing_queue_full", &error.to_string())
        }
        PairingError::InvalidCode => {
            PilotApiError::new(StatusCode::BAD_REQUEST, "invalid_pairing_code", &error.to_string())
        }
        PairingError::NotFound => {
            PilotApiError::new(StatusCode::NOT_FOUND, "pairing_not_found", &error.to_string())
        }
        PairingError::Unauthorized => PilotApiError::new(
            StatusCode::UNAUTHORIZED,
            "pairing_unauthorized",
            &error.to_string(),
        ),
    }
}

fn server_display_name() -> String {
    ["RUSHDINO_SERVER_NAME", "TS_HOSTNAME", "HOSTNAME"]
        .into_iter()
        .find_map(|key| {
            std::env::var(key)
                .ok()
                .map(|val| val.trim().to_owned())
                .filter(|val| !val.is_empty())
        })
        .unwrap_or_else(|| "RushDino Server".to_owned())
}
