use std::net::IpAddr;

use ipnet::IpNet;

use axum::{
    body::{Body, Bytes},
    extract::{ConnectInfo, Request},
    http::{HeaderValue, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use futures::StreamExt;

use rushdino_common::commands::{CommandError, CommandResult, ErrorCode};

use crate::state::AppState;

pub const BODY_MAX_BYTES: usize = 2 * 1024 * 1024;
const BODY_DRAIN_MAX_BYTES: usize = 16 * BODY_MAX_BYTES;

/// Buffers bodies up to [`BODY_MAX_BYTES`]; oversized bodies drain up to [`BODY_DRAIN_MAX_BYTES`] before returning 413.
pub(crate) async fn read_bounded_body(body: Body) -> Result<Bytes, Response> {
    let mut stream = body.into_data_stream();
    let mut buffered = Vec::new();
    let mut seen = 0usize;
    while let Some(chunk) = stream.next().await {
        let Ok(chunk) = chunk else {
            return Err((StatusCode::BAD_REQUEST, "failed to read request body").into_response());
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
        return Err((
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(CommandResult::failed(None, None, None, error)),
        )
            .into_response());
    }
    Ok(Bytes::from(buffered))
}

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
    let trusted = state.runtime.trusted_proxies();
    let ip = extract_ip(&request, &trusted);

    let result = match path.as_str() {
        "/api/chat" => limiters.chat.check(ip),
        "/api/runs" if request.method() == axum::http::Method::POST => limiters.chat.check(ip),
        "/api/pair/start" if request.method() == axum::http::Method::POST => {
            limiters.pair_start.check(ip)
        }
        "/api/pair/complete" if request.method() == axum::http::Method::POST => {
            limiters.pair_complete.check(ip)
        }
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

/// Uses `X-Forwarded-For` only when the TCP peer matches `trusted_proxies`; otherwise returns the raw peer IP to block spoofing.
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
