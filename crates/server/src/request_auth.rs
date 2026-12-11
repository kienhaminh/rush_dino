//! Who a request comes from. Every admission decision lives here: routes admit only the
//! authenticated operator (`AuthenticatedOperator`), signed either with the operator HMAC secret
//! or with a registered desktop's own Ed25519 key (`AuthenticatedDevice` says which), and refuse
//! `tailscale-funnel-request` headers on every route.

use std::{path::Path, sync::Arc};

use axum::{
    extract::{Request, State},
    http::{header, Method, StatusCode},
    middleware::Next,
    response::Response,
};
use rushdino_common::{error::ApiErrorEnvelope, CredentialsConfig, Result};
use rushdino_security::{
    auth_hmac::{verify_request, AuthError, NonceCache},
    device_auth::{is_device_header, verify_device_request, DeviceAuthError},
};

use crate::{middleware::read_bounded_body, state::AppState};

/// The operator's HMAC secret and the nonces it has seen.
pub(crate) struct HmacAuthState {
    secret: Vec<u8>,
    pub(crate) nonce_cache: Arc<NonceCache>,
}

impl HmacAuthState {
    pub(crate) fn new(secret: Vec<u8>) -> Self {
        Self {
            secret,
            nonce_cache: Arc::new(NonceCache::new()),
        }
    }

    pub(crate) fn secret(&self) -> &[u8] {
        &self.secret
    }
}

/// `credentials` with an API secret: the one it carries (the desktop app hands its own per launch),
/// else the credentials file's, written there first when the file has none. Operator
/// authentication has no off switch.
pub(crate) fn with_operator_secret(
    credentials: Arc<CredentialsConfig>,
    credentials_path: &Path,
) -> Result<Arc<CredentialsConfig>> {
    if credentials.api_secret().is_some() {
        return Ok(credentials);
    }
    let secret = CredentialsConfig::ensure_api_secret_at(credentials_path)?;
    let mut credentials = (*credentials).clone();
    credentials.api_secret = Some(secret);
    Ok(Arc::new(credentials))
}

/// The signing key of an API secret: hex-decoded when it is hex, else its bytes.
pub(crate) fn secret_bytes(secret: &str) -> Vec<u8> {
    hex::decode(secret).unwrap_or_else(|_| secret.as_bytes().to_vec())
}

pub const TAILSCALE_FUNNEL_HEADER: &str = "tailscale-funnel-request";

/// The registered desktop a request was signed by; absent for operator-HMAC requests.
#[derive(Clone, Debug)]
pub struct AuthenticatedDevice(pub String);

/// Routes reachable without a signature: liveness, the desktop pairing handshake and trading a
/// one-time connect code for registering a device key.
fn is_open_route(method: &Method, path: &str) -> bool {
    path == "/healthz"
        || (*method == Method::POST
            && matches!(
                path,
                "/api/pair/start" | "/api/pair/complete" | "/api/devices/register"
            ))
}

/// Authenticates every request to the API router.
///
/// The routes of `is_open_route` are unauthenticated; `tailscale-funnel-request` is refused on
/// every route. Every other route is Operator-only and requires a valid operator HMAC signature
/// or the signature of a registered, unrevoked device.
pub async fn auth_middleware(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    if request.headers().contains_key(TAILSCALE_FUNNEL_HEADER) {
        return ApiErrorEnvelope::new(
            "forbidden",
            "tailscale funnel requests are forbidden",
            false,
        )
        .into_response(StatusCode::FORBIDDEN);
    }

    let path = request.uri().path().to_owned();
    if is_open_route(request.method(), &path) {
        let (parts, body) = request.into_parts();
        let body_bytes = match read_bounded_body(body).await {
            Ok(bytes) => bytes,
            Err(response) => return *response,
        };
        return next
            .run(Request::from_parts(
                parts,
                axum::body::Body::from(body_bytes),
            ))
            .await;
    }

    let Some(auth_value) = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
    else {
        return ApiErrorEnvelope::new("unauthenticated", "missing Authorization header", false)
            .into_response(StatusCode::UNAUTHORIZED);
    };
    let method = request.method().as_str().to_owned();
    // Bundle imports may contain media. Bound the total memory spent buffering
    // these signed requests before and during verification and ZIP decoding.
    static ARCHIVE_SLOT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let importing = method == "POST" && path == "/api/knowledge/import";
    let _slot = if importing {
        match ARCHIVE_SLOT.try_acquire() {
            Ok(slot) => Some(slot),
            Err(_) => {
                return ApiErrorEnvelope::new(
                    "busy",
                    "another Knowledge import is in progress",
                    true,
                )
                .into_response(StatusCode::TOO_MANY_REQUESTS)
            }
        }
    } else {
        None
    };
    let (mut parts, body) = request.into_parts();
    let limit = if importing {
        crate::knowledge_bundle::MAX_ARCHIVE
    } else {
        crate::middleware::BODY_MAX_BYTES
    };
    let body_bytes = match crate::middleware::read_body_with_limit(body, limit).await {
        Ok(bytes) => bytes,
        Err(response) => return *response,
    };
    if is_device_header(&auth_value) {
        let devices = &state.devices;
        let result = verify_device_request(
            &auth_value,
            rushdino_common::time::unix_secs(),
            &method,
            &path,
            &body_bytes,
            |device_id| devices.key_of(device_id),
            &state.hmac_auth.nonce_cache,
        );
        return match result {
            Ok(device_id) => {
                devices.touch(&device_id);
                parts.extensions.insert(state.operator.principal());
                parts.extensions.insert(AuthenticatedDevice(device_id));
                next.run(Request::from_parts(
                    parts,
                    axum::body::Body::from(body_bytes),
                ))
                .await
            }
            Err(error) => {
                tracing::warn!("device auth rejected: {error}");
                let (code, message) = match error {
                    DeviceAuthError::TimestampExpired => {
                        ("unauthenticated", "timestamp out of window")
                    }
                    DeviceAuthError::ReplayedNonce => ("unauthenticated", "replayed nonce"),
                    DeviceAuthError::UnknownDevice => (
                        "device_unknown",
                        "this device is not registered with the server or was revoked",
                    ),
                    DeviceAuthError::InvalidSignature => ("unauthenticated", "invalid signature"),
                    _ => ("unauthenticated", "unauthorized"),
                };
                ApiErrorEnvelope::new(code, message, false).into_response(StatusCode::UNAUTHORIZED)
            }
        };
    }
    let result = verify_request(
        &auth_value,
        rushdino_common::time::unix_secs(),
        &method,
        &path,
        &body_bytes,
        state.hmac_auth.secret(),
        &state.hmac_auth.nonce_cache,
    );
    match result {
        Ok(()) => {
            parts.extensions.insert(state.operator.principal());
            next.run(Request::from_parts(
                parts,
                axum::body::Body::from(body_bytes),
            ))
            .await
        }
        Err(e) => {
            tracing::warn!("hmac auth rejected: {e}");
            let msg = match e {
                AuthError::TimestampExpired => "timestamp out of window",
                AuthError::ReplayedNonce => "replayed nonce",
                AuthError::InvalidSignature => "invalid signature",
                _ => "unauthorized",
            };
            ApiErrorEnvelope::new("unauthenticated", msg, false)
                .into_response(StatusCode::UNAUTHORIZED)
        }
    }
}
