//! Desktop-only, challenge-bound pairing routes. Approving a pairing registers the desktop's own
//! device key (`operator_devices`); the operator HMAC secret never leaves the server.
use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use rushdino_common::{AppError, RefusalKind};
use rushdino_security::{
    device_auth::decode_public_key,
    pairing::{CompleteOutcome, PairingError},
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::state::AppState;

/// Unifies pairing HTTP responses on the shared `{ error, code, retryable }` envelope
/// while preserving 401 and 429 statuses that `AppError` does not model.
pub enum PairingApiError {
    App(AppError),
    Http {
        status: StatusCode,
        code: &'static str,
        message: String,
    },
}

impl From<AppError> for PairingApiError {
    fn from(error: AppError) -> Self {
        Self::App(error)
    }
}

impl IntoResponse for PairingApiError {
    fn into_response(self) -> Response {
        match self {
            Self::App(error) => error.into_response(),
            Self::Http {
                status,
                code,
                message,
            } => (
                status,
                Json(json!({
                    "error": message,
                    "code": code,
                    "retryable": false,
                })),
            )
                .into_response(),
        }
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct StartPairRequest {
    device_name: String,
    challenge_hash: String,
    /// The desktop's Ed25519 device key (base64url). Desktops from before device keys send none.
    #[serde(default)]
    public_key: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct CompletePairRequest {
    request_id: String,
    request_secret: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct PairCodeRequest {
    code: String,
}

/// `POST /api/pair/start`: initiates a challenge-bound pairing request from RushDino Desktop.
pub async fn start(
    State(state): State<AppState>,
    Json(request): Json<StartPairRequest>,
) -> Result<Json<Value>, PairingApiError> {
    let public_key = request
        .public_key
        .as_deref()
        .ok_or_else(|| AppError::Refused {
            kind: RefusalKind::Invalid,
            code: "desktop_update_required",
            message: "This server registers a key for each desktop. Update RushDino Desktop, then \
                  connect again."
                .to_owned(),
        })?;
    if decode_public_key(public_key).is_none() {
        return Err(AppError::Refused {
            kind: RefusalKind::Invalid,
            code: "invalid_public_key",
            message: "publicKey must be a base64url Ed25519 public key.".to_owned(),
        }
        .into());
    }
    let started = state
        .pairing
        .start(&request.device_name, &request.challenge_hash, public_key)
        .map_err(map_pairing_error)?;
    tracing::info!(request_id = %started.request_id, "desktop pairing request started");
    Ok(Json(json!({
        "requestId": started.request_id,
        "code": started.code,
        "expiresInSecs": started.expires_in_secs,
    })))
}

/// `POST /api/pair/complete`: once the operator approved, registers the desktop's device key.
pub async fn complete(
    State(state): State<AppState>,
    Json(request): Json<CompletePairRequest>,
) -> Result<(StatusCode, Json<Value>), PairingApiError> {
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
        CompleteOutcome::Denied => Err(AppError::Refused {
            kind: RefusalKind::Forbidden,
            code: "pairing_denied",
            message: "Pairing request was denied.".to_owned(),
        }
        .into()),
        CompleteOutcome::Approved {
            device_name,
            public_key,
        } => {
            let key = decode_public_key(&public_key).ok_or_else(|| {
                AppError::Validation("a pairing kept a key that does not decode".to_owned())
            })?;
            let device = state.devices.register(&device_name, &key).await?;
            tracing::info!(device_id = %device.id, device_name = %device.name, "desktop pairing completed");
            Ok((
                StatusCode::OK,
                Json(json!({
                    "status": "approved",
                    "deviceId": device.id,
                    "serverName": server_display_name(),
                    "version": env!("CARGO_PKG_VERSION"),
                })),
            ))
        }
    }
}

/// `GET /api/pair/requests`: lists pending desktop pairing requests for operator approval.
pub async fn list_requests(State(state): State<AppState>) -> Result<Json<Value>, PairingApiError> {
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
    Json(request): Json<PairCodeRequest>,
) -> Result<Json<Value>, PairingApiError> {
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
    Json(request): Json<PairCodeRequest>,
) -> Result<Json<Value>, PairingApiError> {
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

fn map_pairing_error(error: PairingError) -> PairingApiError {
    match error {
        PairingError::InvalidDeviceName => AppError::Refused {
            kind: RefusalKind::Invalid,
            code: "invalid_device_name",
            message: error.to_string(),
        }
        .into(),
        PairingError::InvalidChallengeHash => AppError::Refused {
            kind: RefusalKind::Invalid,
            code: "invalid_challenge_hash",
            message: error.to_string(),
        }
        .into(),
        PairingError::TooManyPending => PairingApiError::Http {
            status: StatusCode::TOO_MANY_REQUESTS,
            code: "pairing_queue_full",
            message: error.to_string(),
        },
        PairingError::InvalidCode => AppError::Refused {
            kind: RefusalKind::Invalid,
            code: "invalid_pairing_code",
            message: error.to_string(),
        }
        .into(),
        PairingError::NotFound => AppError::NotFound(error.to_string()).into(),
        PairingError::Unauthorized => PairingApiError::Http {
            status: StatusCode::UNAUTHORIZED,
            code: "pairing_unauthorized",
            message: error.to_string(),
        },
    }
}

pub(crate) fn server_display_name() -> String {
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
