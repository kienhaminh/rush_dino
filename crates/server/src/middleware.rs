use std::net::IpAddr;

use ipnet::IpNet;

use axum::{
    body::Body,
    extract::{ConnectInfo, Request},
    http::{HeaderValue, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use futures::StreamExt;
use tower_http::cors::CorsLayer;

use rushdino_common::commands::{CommandError, CommandResult, ErrorCode};
use rushdino_common::AppConfig;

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
        "/api/runs" if request.method() == axum::http::Method::POST => limiters.chat.check(ip),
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
