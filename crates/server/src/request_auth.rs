//! Who a request comes from. Every admission decision lives here: routes admit only the
//! authenticated operator (`AuthenticatedOperator`), signed either with the operator HMAC secret
//! or with a registered desktop's own Ed25519 key (`AuthenticatedDevice` says which), and refuse
//! `tailscale-funnel-request` headers on every route. Where a request came in
//! ([`Ingress`]) decides which of these it may use.

use std::{net::IpAddr, path::Path, sync::Arc, time::Instant};

use axum::{
    extract::{Request, State},
    http::{header, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::Response,
};
use rushdino_common::{error::ApiErrorEnvelope, CredentialsConfig, Result};
use rushdino_security::{
    auth_hmac::{verify_request, AuthError, NonceCache},
    device_auth::{is_device_header, precheck_device_request, DeviceAuthError},
};

use crate::{
    middleware::{extract_ip, read_bounded_body, read_small_body},
    remote::Ingress,
    state::AppState,
};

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
    (path == "/api/railway/pair/callback" && *method == Method::GET)
        || path == "/healthz"
        || (*method == Method::POST
            && matches!(
                path,
                "/api/pair/start"
                    | "/api/pair/complete"
                    | "/api/devices/register"
                    | "/api/railway/pair/start"
                    | "/api/railway/pair/poll"
            ))
}

/// Marks an unsigned `/healthz` from another computer: it learns only what a desktop needs
/// before it connects.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AnonymousHealthCheck;

/// The most an unsigned request from another computer may send (registering with a code).
const UNSIGNED_REMOTE_BODY_MAX: usize = 16 * 1024;

/// Authenticates every request to the API router.
///
/// `tailscale-funnel-request` is refused on every route. A request from this computer
/// ([`Ingress::Local`]) may use the routes of `is_open_route` unsigned and every other route with
/// the operator HMAC signature or a registered device's signature. A request from another
/// computer ([`Ingress::Remote`]) must be signed by a registered device, except `/healthz` and
/// registering with a connect code; pairing without a code and the operator secret stay on this
/// computer. Its failed signatures count against its address, which is shut out for a while
/// after too many.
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
    let ingress = request
        .extensions()
        .get::<Ingress>()
        .copied()
        .unwrap_or(Ingress::Remote);
    match ingress {
        Ingress::Local => local_request(&state, request, next).await,
        Ingress::Remote => remote_request(&state, request, next).await,
    }
}

async fn local_request(state: &AppState, request: Request, next: Next) -> Response {
    if !is_open_route(request.method(), request.uri().path()) {
        return signed_request(state, request, next, None).await;
    }
    let (parts, body) = request.into_parts();
    let body_bytes = match read_bounded_body(body).await {
        Ok(bytes) => bytes,
        Err(response) => return *response,
    };
    next.run(Request::from_parts(
        parts,
        axum::body::Body::from(body_bytes),
    ))
    .await
}

async fn remote_request(state: &AppState, mut request: Request, next: Next) -> Response {
    let ip = extract_ip(&request, &state.runtime.trusted_proxies());
    if let Some(wait) = state.remote.lockout.blocked_for(ip, Instant::now()) {
        return with_retry_after(
            ApiErrorEnvelope::new(
                "address_blocked",
                "too many failed signatures from this address; try again later",
                true,
            )
            .into_response(StatusCode::TOO_MANY_REQUESTS),
            wait.as_secs().max(1),
        );
    }
    let signed = request.headers().contains_key(header::AUTHORIZATION);
    let post = *request.method() == Method::POST;
    match request.uri().path() {
        "/healthz" if !signed => {
            request.extensions_mut().insert(AnonymousHealthCheck);
            next.run(request).await
        }
        "/api/pair/start" | "/api/pair/complete" if post => ApiErrorEnvelope::new(
            "pairing_needs_code",
            "Pairing without a code works only on the server's own computer or through \
             Tailscale. Make a connect code on the server (rushdino connect-code) and paste it \
             into the desktop.",
            false,
        )
        .into_response(StatusCode::FORBIDDEN),
        "/api/devices/register" if post => register_with_code(state, request, next, ip).await,
        "/api/railway/pair/start" | "/api/railway/pair/poll" if post => {
            railway_request(state, request, next).await
        }
        "/api/railway/pair/callback" if *request.method() == Method::GET => {
            railway_request(state, request, next).await
        }
        _ => signed_request(state, request, next, Some(ip)).await,
    }
}

async fn railway_request(state: &AppState, request: Request, next: Next) -> Response {
    if request.uri().path() != "/api/railway/pair/poll" && !state.remote.admits_registration() {
        return with_retry_after(
            ApiErrorEnvelope::new("rate_limited", "too many pairing requests", true)
                .into_response(StatusCode::TOO_MANY_REQUESTS),
            10,
        );
    }
    let (parts, body) = request.into_parts();
    let body = match read_small_body(body, UNSIGNED_REMOTE_BODY_MAX).await {
        Ok(body) => body,
        Err(response) => return *response,
    };
    next.run(Request::from_parts(parts, axum::body::Body::from(body)))
        .await
}

/// Trading a connect code from another computer: few at a time from everyone, a small body, and
/// a refused code counts like a failed signature.
async fn register_with_code(
    state: &AppState,
    request: Request,
    next: Next,
    ip: IpAddr,
) -> Response {
    if !state.remote.admits_registration() {
        return with_retry_after(
            ApiErrorEnvelope::new(
                "rate_limited",
                "too many devices are registering right now; try again in a minute",
                true,
            )
            .into_response(StatusCode::TOO_MANY_REQUESTS),
            10,
        );
    }
    let (parts, body) = request.into_parts();
    let body_bytes = match read_small_body(body, UNSIGNED_REMOTE_BODY_MAX).await {
        Ok(bytes) => bytes,
        Err(response) => {
            state.remote.record_failure(ip, state.pool());
            return *response;
        }
    };
    let response = next
        .run(Request::from_parts(
            parts,
            axum::body::Body::from(body_bytes),
        ))
        .await;
    let status = response.status();
    if status.is_client_error() && status != StatusCode::TOO_MANY_REQUESTS {
        state.remote.record_failure(ip, state.pool());
    }
    response
}

/// A request that must be signed. `remote` is the address of a request from another computer:
/// it may not use the operator secret, and its failures count against that address.
async fn signed_request(
    state: &AppState,
    request: Request,
    next: Next,
    remote: Option<IpAddr>,
) -> Response {
    let failed = || {
        if let Some(ip) = remote {
            state.remote.record_failure(ip, state.pool());
        }
    };
    let Some(auth_value) = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
    else {
        failed();
        return ApiErrorEnvelope::new("unauthenticated", "missing Authorization header", false)
            .into_response(StatusCode::UNAUTHORIZED);
    };
    let method = request.method().as_str().to_owned();
    let path = request.uri().path().to_owned();
    // Signatures cover the query string too (API version 3).
    let target = request
        .uri()
        .path_and_query()
        .map_or_else(|| path.clone(), |target| target.as_str().to_owned());

    if is_device_header(&auth_value) {
        let devices = &state.devices;
        // Who signed and when, checked before any body is read.
        let checked = match precheck_device_request(
            &auth_value,
            rushdino_common::time::unix_secs(),
            |device_id| devices.key_of(device_id),
        ) {
            Ok(checked) => checked,
            Err(error) => {
                if counts_against_address(&error) {
                    failed();
                }
                return device_refusal(error);
            }
        };
        let (mut parts, body) = request.into_parts();
        let (_slot, body_bytes) = match read_signed_body(&method, &path, body).await {
            Ok(read) => read,
            Err(response) => return *response,
        };
        return match checked.verify(&method, &target, &body_bytes, &state.hmac_auth.nonce_cache) {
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
                if counts_against_address(&error) {
                    failed();
                }
                device_refusal(error)
            }
        };
    }

    if remote.is_some() {
        failed();
        return ApiErrorEnvelope::new(
            "operator_secret_local_only",
            "The operator secret works only on the server's own computer or through Tailscale. \
             Connect this desktop with a connect code.",
            false,
        )
        .into_response(StatusCode::UNAUTHORIZED);
    }
    let (mut parts, body) = request.into_parts();
    let (_slot, body_bytes) = match read_signed_body(&method, &path, body).await {
        Ok(read) => read,
        Err(response) => return *response,
    };
    let result = verify_request(
        &auth_value,
        rushdino_common::time::unix_secs(),
        &method,
        &target,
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

/// Reads a signed request's body; Knowledge imports may be larger, one at a time (the slot is
/// held until the request finishes).
async fn read_signed_body(
    method: &str,
    path: &str,
    body: axum::body::Body,
) -> std::result::Result<
    (
        Option<tokio::sync::SemaphorePermit<'static>>,
        axum::body::Bytes,
    ),
    Box<Response>,
> {
    // Bundle imports may contain media. Bound the total memory spent buffering
    // these signed requests before and during verification and ZIP decoding.
    static ARCHIVE_SLOT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let importing = method == "POST" && path == "/api/knowledge/import";
    let slot = if importing {
        match ARCHIVE_SLOT.try_acquire() {
            Ok(slot) => Some(slot),
            Err(_) => {
                return Err(Box::new(
                    ApiErrorEnvelope::new("busy", "another Knowledge import is in progress", true)
                        .into_response(StatusCode::TOO_MANY_REQUESTS),
                ))
            }
        }
    } else {
        None
    };
    let limit = if importing {
        crate::knowledge_bundle::MAX_ARCHIVE
    } else {
        crate::middleware::BODY_MAX_BYTES
    };
    let body = crate::middleware::read_body_with_limit(body, limit).await?;
    Ok((slot, body))
}

/// Failures a desktop that holds its key does not make: a stale clock or a revoked device does
/// not count against an address.
fn counts_against_address(error: &DeviceAuthError) -> bool {
    !matches!(
        error,
        DeviceAuthError::TimestampExpired
            | DeviceAuthError::UnknownDevice
            | DeviceAuthError::NonceCacheFull
    )
}

fn device_refusal(error: DeviceAuthError) -> Response {
    tracing::warn!("device auth rejected: {error}");
    let (code, message) = match error {
        DeviceAuthError::TimestampExpired => ("unauthenticated", "timestamp out of window"),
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

fn with_retry_after(mut response: Response, secs: u64) -> Response {
    if let Ok(value) = HeaderValue::from_str(&secs.to_string()) {
        response.headers_mut().insert(header::RETRY_AFTER, value);
    }
    response
}
