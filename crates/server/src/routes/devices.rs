//! Desktops registered with their own key: connect codes, registration, the device list,
//! renaming and revoking.
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Extension, Json,
};
use rushdino_common::{connect_code::ConnectCode, AppError, RefusalKind, Result};
use rushdino_security::device_auth::{decode_public_key, verify_registration};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    devices::{record_device, CodeSource, Device},
    request_auth::AuthenticatedDevice,
    routes::common::EmptyBody,
    state::AppState,
};

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct RegisterWithCodeRequest {
    /// The token of a connect code, or the whole `rdc1-…` code.
    connect_code: String,
    device_name: String,
    public_key: String,
    /// Ed25519 signature over `rushdino-device-register-v1:<token>:<publicKey>`.
    signature: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct RegisterDeviceRequest {
    name: String,
    public_key: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct RenameDeviceRequest {
    name: String,
}

fn invalid_key() -> AppError {
    AppError::Refused {
        kind: RefusalKind::Invalid,
        code: "invalid_public_key",
        message: "publicKey must be a base64url Ed25519 public key, signed with its private key."
            .to_owned(),
    }
}

fn registered(device: &Device) -> Value {
    json!({
        "deviceId": device.id,
        "serverName": crate::devices::server_display_name(),
        "version": env!("CARGO_PKG_VERSION"),
        "apiVersion": crate::devices::API_VERSION,
    })
}

/// `POST /api/devices/register` (unsigned): trades a one-time connect code for registering the
/// caller's device key.
pub async fn register_with_code(
    State(state): State<AppState>,
    Json(request): Json<RegisterWithCodeRequest>,
) -> Result<(StatusCode, Json<Value>)> {
    let token = ConnectCode::parse(&request.connect_code)
        .map(|code| code.token)
        .unwrap_or_default();
    let key = verify_registration(&token, &request.public_key, &request.signature)
        .map_err(|_| invalid_key())?;
    let device = state
        .devices
        .redeem(&token, &request.device_name, &key)
        .await?;
    tracing::info!(device_id = %device.id, device_name = %device.name, "device registered with a connect code");
    record_device(&state.pool(), "device_registered", &device, "connect_code").await;
    Ok((StatusCode::CREATED, Json(registered(&device))))
}

/// `POST /api/devices`: registers another key for the signed-in operator. A desktop that still
/// holds the operator HMAC secret uses it once to move to its own key.
pub async fn register(
    State(state): State<AppState>,
    Json(request): Json<RegisterDeviceRequest>,
) -> Result<(StatusCode, Json<Value>)> {
    let key = decode_public_key(&request.public_key).ok_or_else(invalid_key)?;
    let device = state.devices.register(&request.name, &key).await?;
    tracing::info!(device_id = %device.id, device_name = %device.name, "device registered by a signed request");
    record_device(
        &state.pool(),
        "device_registered",
        &device,
        "signed_request",
    )
    .await;
    Ok((StatusCode::CREATED, Json(registered(&device))))
}

/// `GET /api/devices`: every registered device, revoked ones too (`current` marks the caller),
/// and the addresses the remote port has shut out for now.
pub async fn list(
    State(state): State<AppState>,
    caller: Option<Extension<AuthenticatedDevice>>,
) -> Result<Json<Value>> {
    let current = caller.map(|Extension(AuthenticatedDevice(id))| id);
    let devices: Vec<Value> = state
        .devices
        .list()
        .await?
        .into_iter()
        .map(|device| {
            let is_current = current.as_deref() == Some(device.id.as_str());
            let mut value = serde_json::to_value(&device).expect("device serializes");
            value["current"] = Value::Bool(is_current);
            if let Some(live) = state.client_gateway.device_status(&device.id) {
                value["online"] = Value::Bool(true);
                value["platform"] = Value::String(live.platform);
                value["arch"] = Value::String(live.arch);
                value["capabilities"] = json!(live.capabilities);
                value["tools"] = json!(live.tools.iter().map(|t| &t.name).collect::<Vec<_>>());
                value["connectedAt"] = json!(live.connected_at_unix);
            } else {
                value["online"] = Value::Bool(false);
            }
            value
        })
        .collect();
    let connected_devices = state.client_gateway.connected_devices();
    // Addresses the remote port shut out after too many failed signatures.
    let blocked: Vec<Value> = state
        .remote
        .lockout
        .blocked(std::time::Instant::now())
        .into_iter()
        .map(|(address, left)| {
            json!({ "address": address.to_string(), "retryAfterSecs": left.as_secs().max(1) })
        })
        .collect();
    Ok(Json(json!({
        "devices": devices,
        "connectedDevices": connected_devices,
        "blockedAddresses": blocked
    })))
}

/// `PATCH /api/devices/:id`
pub async fn rename(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(request): Json<RenameDeviceRequest>,
) -> Result<Json<Device>> {
    Ok(Json(state.devices.rename(&id, &request.name).await?))
}

/// `POST /api/devices/:id/revoke`: the device's key stops working at once.
pub async fn revoke(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(_): Json<EmptyBody>,
) -> Result<Json<Device>> {
    let device = state.devices.revoke(&id).await?;
    tracing::info!(device_id = %device.id, device_name = %device.name, "device revoked");
    record_device(&state.pool(), "device_revoked", &device, "operator").await;
    Ok(Json(device))
}

/// `POST /api/devices/connect-codes`: a one-time code for one more device, valid 15 minutes.
/// Unused codes made earlier stop working. The caller adds the server's address to it.
pub async fn create_connect_code(
    State(state): State<AppState>,
    caller: Option<Extension<AuthenticatedDevice>>,
    Json(_): Json<EmptyBody>,
) -> Result<Json<Value>> {
    let source = if caller.is_some() {
        CodeSource::Desktop
    } else {
        CodeSource::Cli
    };
    let (token, expires_in_secs) = state.devices.create_code(source).await?;
    let mut answer = json!({
        "token": token,
        "expiresInSecs": expires_in_secs,
    });
    // The remote port's address and the pin of the certificate the server made itself, for
    // the caller to put in the code; a server without a remote port has neither.
    if let Some(url) = &state.remote.public_url {
        answer["url"] = Value::String(url.clone());
    }
    if let Some(pin) = &state.remote.pin {
        answer["certSha256"] = Value::String(pin.clone());
    }
    Ok(Json(answer))
}
