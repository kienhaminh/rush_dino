use std::{net::IpAddr, sync::Arc};

use ipnet::IpNet;

use axum::{
    body::Body,
    extract::{ConnectInfo, Request},
    http::{header, HeaderValue, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use futures::StreamExt;
use tower_http::cors::CorsLayer;

use rushdino_agent::caller_tokens::CALLER_TOKEN_HEADER;
use rushdino_common::commands::{CommandError, CommandResult, ErrorCode};
use rushdino_common::AppConfig;
use rushdino_security::auth_hmac::{verify_request, AuthError, NonceCache};

use crate::routes::providers::{MODEL_SOURCE_HEADER, REMOTE_VERIFIED_HEADER};
use crate::state::AppState;

// ---------------------------------------------------------------------------
// CORS
// ---------------------------------------------------------------------------

/// Build a CORS layer that restricts allowed origins to those in `config`.
///
/// If the `security.allowed_origins` list is empty, falls back to a
/// localhost-only policy (safe default for local dev).
pub fn cors_layer(config: &AppConfig) -> CorsLayer {
    let cors = CorsLayer::new()
        .allow_methods(tower_http::cors::Any)
        .allow_headers(tower_http::cors::Any)
        .expose_headers([MODEL_SOURCE_HEADER, REMOTE_VERIFIED_HEADER]);
    let origins = &config.security.allowed_origins;
    if origins.is_empty() {
        let localhost: HeaderValue = "http://localhost:3000".parse().expect("valid origin");
        return cors.allow_origin(localhost);
    }

    let parsed: Vec<HeaderValue> = origins
        .iter()
        .filter_map(|o| o.parse::<HeaderValue>().ok())
        .collect();

    if parsed.is_empty() {
        tracing::error!(
            "cors: allowed_origins is non-empty but all entries failed to parse as valid \
             HTTP origin headers — falling back to localhost-only policy. \
             Fix the values in security.allowed_origins."
        );
        let localhost: HeaderValue = "http://localhost:3000".parse().expect("valid origin");
        return cors.allow_origin(localhost);
    }

    cors.allow_origin(parsed)
}

// ---------------------------------------------------------------------------
// Request body limit
// ---------------------------------------------------------------------------

pub const BODY_MAX_BYTES: usize = 2 * 1024 * 1024;
const BODY_DRAIN_MAX_BYTES: usize = 16 * BODY_MAX_BYTES;

/// Buffers every request body up to [`BODY_MAX_BYTES`]. A larger body is
/// read to its end, up to [`BODY_DRAIN_MAX_BYTES`], then refused with a
/// typed 413.
pub async fn body_limit_middleware(request: Request, next: Next) -> Response {
    let (parts, body) = request.into_parts();
    let mut stream = body.into_data_stream();
    let mut buffered = Vec::new();
    let mut seen = 0usize;
    while let Some(chunk) = stream.next().await {
        let Ok(chunk) = chunk else {
            return (StatusCode::BAD_REQUEST, "failed to read request body").into_response();
        };
        seen += chunk.len();
        if seen <= BODY_MAX_BYTES {
            buffered.extend_from_slice(&chunk);
        } else if seen > BODY_DRAIN_MAX_BYTES {
            break;
        }
    }
    if seen > BODY_MAX_BYTES {
        let error = CommandError::new(
            ErrorCode::PayloadTooLarge,
            format!("request body exceeds {BODY_MAX_BYTES} bytes"),
        )
        .with_details(serde_json::json!({"limitBytes": BODY_MAX_BYTES}));
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(CommandResult::failed(None, None, None, error)),
        )
            .into_response();
    }
    next.run(Request::from_parts(parts, Body::from(buffered)))
        .await
}

// ---------------------------------------------------------------------------
// HMAC auth middleware
// ---------------------------------------------------------------------------

/// Shared HMAC authentication state, held in the Axum app state.
pub struct HmacAuthState {
    pub secret: Vec<u8>,
    pub nonce_cache: Arc<NonceCache>,
}

impl HmacAuthState {
    pub fn new(secret: Vec<u8>) -> Self {
        Self {
            secret,
            nonce_cache: Arc::new(NonceCache::new()),
        }
    }
}

/// Axum middleware that enforces HMAC-SHA256 authentication.
///
/// Skips auth for `/healthz` (liveness probe).
/// Returns `401 Unauthorized` on any auth failure.
pub async fn hmac_auth_middleware(
    axum::extract::State(state): axum::extract::State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let path = request.uri().path().to_owned();

    // Exempt health check from auth so load balancers can probe freely
    if path == "/healthz" {
        return next.run(request).await;
    }

    // An agent's caller token authenticates its request on its own (ADR 0061). A token that does
    // not resolve is refused, never treated as the operator.
    if let Some(token) = request.headers().get(CALLER_TOKEN_HEADER) {
        if request.headers().contains_key(header::AUTHORIZATION)
            || request
                .headers()
                .contains_key(crate::commands::http::TASK_TOKEN_HEADER)
        {
            return (StatusCode::UNAUTHORIZED, "ambiguous credentials").into_response();
        }
        let caller = token
            .to_str()
            .ok()
            .and_then(|token| state.runtime.caller_tokens().resolve(token));
        let Some(caller) = caller else {
            return (
                StatusCode::UNAUTHORIZED,
                "unknown, revoked or expired caller token",
            )
                .into_response();
        };
        let mut request = request;
        request
            .extensions_mut()
            .insert(crate::routes::AuthenticatedCaller(caller));
        // The token stands in for the operator's signature; routes narrow the call to the agent.
        if let Some(principal) = state.orchestration.principal() {
            request.extensions_mut().insert(principal);
        }
        return next.run(request).await;
    }

    if request
        .extensions()
        .get::<crate::web_host::WebGatewayRequest>()
        .is_some()
    {
        let mut request = request;
        if state.hmac_auth.is_some() {
            if let Some(principal) = state.orchestration.principal() {
                request.extensions_mut().insert(principal);
            }
        }
        return next.run(request).await;
    }

    // Task credentials are validated by the command routes and nowhere else.
    if request
        .headers()
        .contains_key(crate::commands::http::TASK_TOKEN_HEADER)
    {
        if !path.starts_with("/api/commands/v1/") {
            return (
                StatusCode::FORBIDDEN,
                axum::Json(serde_json::json!({"error": "task_credential_not_accepted"})),
            )
                .into_response();
        }
        if request.headers().contains_key(header::AUTHORIZATION) {
            return (StatusCode::UNAUTHORIZED, "ambiguous credentials").into_response();
        }
        return next.run(request).await;
    }

    let hmac_state = match &state.hmac_auth {
        Some(s) => s,
        None => return next.run(request).await, // auth not enabled
    };

    let auth_header = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);

    let Some(auth_value) = auth_header else {
        return (StatusCode::UNAUTHORIZED, "missing Authorization header").into_response();
    };

    let method = request.method().as_str().to_owned();

    // Buffer the body so we can hash it, then reconstruct the request
    let (mut parts, body) = request.into_parts();
    let body_bytes = match axum::body::to_bytes(body, BODY_MAX_BYTES).await {
        Ok(b) => b,
        Err(_) => return (StatusCode::BAD_REQUEST, "failed to read request body").into_response(),
    };

    let now_unix = rushdino_common::time::unix_secs();

    let result = verify_request(
        &auth_value,
        now_unix,
        &method,
        &path,
        &body_bytes,
        &hmac_state.secret,
        &hmac_state.nonce_cache,
    );

    match result {
        Ok(()) => {
            if let Some(principal) = state.orchestration.principal() {
                parts.extensions.insert(principal);
            }
            let request = Request::from_parts(parts, axum::body::Body::from(body_bytes));
            next.run(request).await
        }
        Err(e) => {
            tracing::warn!("hmac auth rejected: {e}");
            let msg = match e {
                AuthError::TimestampExpired => "timestamp out of window",
                AuthError::ReplayedNonce => "replayed nonce",
                AuthError::InvalidSignature => "invalid signature",
                _ => "unauthorized",
            };
            (StatusCode::UNAUTHORIZED, msg).into_response()
        }
    }
}

// ---------------------------------------------------------------------------
// Rate limiting middleware
// ---------------------------------------------------------------------------

/// Axum middleware that applies per-IP GCRA rate limiting.
///
/// Returns `429 Too Many Requests` with a `Retry-After` header when a limit
/// is exceeded.
pub async fn rate_limit_middleware(
    axum::extract::State(state): axum::extract::State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let limiters = match &state.rate_limiters {
        Some(l) => l,
        None => return next.run(request).await,
    };

    let path = request.uri().path().to_owned();
    let trusted: Vec<IpNet> = state
        .config()
        .security
        .trusted_proxies
        .iter()
        .filter_map(|s| s.parse().ok())
        .collect();
    let ip = extract_ip(&request, &trusted);

    let result = match path.as_str() {
        "/api/chat" => limiters.chat.check(ip),
        "/api/ws/chat" => limiters.ws_chat.check(ip),
        p if p.starts_with("/api/conversations") => limiters.conversations.check(ip),
        _ => Ok(()),
    };

    match result {
        Ok(()) => next.run(request).await,
        Err(e) => {
            let retry_after_secs = match e {
                rushdino_security::rate_limit::RateLimitError::Exceeded { retry_after_secs } => {
                    retry_after_secs
                }
            };
            tracing::debug!(
                "rate limit exceeded for {ip} on {path}; retry after {retry_after_secs}s"
            );
            let mut resp = (StatusCode::TOO_MANY_REQUESTS, "rate limit exceeded").into_response();
            if let Ok(v) = HeaderValue::from_str(&retry_after_secs.to_string()) {
                resp.headers_mut().insert("Retry-After", v);
            }
            resp
        }
    }
}

/// Extract the client IP address, honoring `X-Forwarded-For` only when the
/// TCP peer address belongs to a configured trusted proxy CIDR.
///
/// When `trusted_proxies` is empty (the default), `X-Forwarded-For` is never
/// trusted and the raw TCP peer address is always returned — preventing IP
/// spoofing by any client that can set arbitrary headers.
fn extract_ip(request: &Request, trusted_proxies: &[IpNet]) -> IpAddr {
    let peer_ip = request
        .extensions()
        .get::<ConnectInfo<std::net::SocketAddr>>()
        .map(|ci| ci.0.ip())
        .unwrap_or_else(|| "0.0.0.0".parse().unwrap());

    // Only honor XFF when the peer is a configured trusted proxy.
    if !trusted_proxies.is_empty() && trusted_proxies.iter().any(|net| net.contains(&peer_ip)) {
        if let Some(forwarded) = request
            .headers()
            .get("X-Forwarded-For")
            .and_then(|v| v.to_str().ok())
        {
            if let Some(first) = forwarded.split(',').next() {
                if let Ok(ip) = first.trim().parse::<IpAddr>() {
                    return ip;
                }
            }
        }
    }

    peer_ip
}
