use std::net::IpAddr;

use ipnet::IpNet;

use axum::{
    body::{Body, Bytes},
    extract::{ConnectInfo, Request},
    http::{HeaderValue, StatusCode},
    middleware::Next,
    response::Response,
};
use futures::StreamExt;

use rushdino_common::error::ApiErrorEnvelope;

use crate::state::AppState;

pub const BODY_MAX_BYTES: usize = 2 * 1024 * 1024;
const BODY_DRAIN_MAX_BYTES: usize = 16 * BODY_MAX_BYTES;

/// Buffers bodies up to [`BODY_MAX_BYTES`]; oversized bodies drain up to [`BODY_DRAIN_MAX_BYTES`] before returning 413.
/// The error is the response to send, boxed because `Response` is large.
pub(crate) async fn read_bounded_body(body: Body) -> Result<Bytes, Box<Response>> {
    read_body_with_limit(body, BODY_MAX_BYTES).await
}

pub(crate) async fn read_body_with_limit(body: Body, limit: usize) -> Result<Bytes, Box<Response>> {
    use axum::body::HttpBody;
    let hint = body.size_hint();
    if hint.exact() == Some(0) {
        return Ok(Bytes::new());
    }
    let initial_cap = usize::try_from(
        hint.exact()
            .or_else(|| {
                let lower = hint.lower();
                (lower > 0).then_some(lower)
            })
            .unwrap_or(0)
            .min(BODY_MAX_BYTES as u64),
    )
    .unwrap_or(BODY_MAX_BYTES);
    let mut stream = body.into_data_stream();
    let mut buffered = Vec::with_capacity(initial_cap);
    let mut seen = 0usize;
    while let Some(chunk) = stream.next().await {
        let Ok(chunk) = chunk else {
            return Err(Box::new(
                ApiErrorEnvelope::new("bad_request", "failed to read request body", false)
                    .into_response(StatusCode::BAD_REQUEST),
            ));
        };
        seen += chunk.len();
        if seen <= limit {
            buffered.extend_from_slice(&chunk);
        } else if seen > BODY_DRAIN_MAX_BYTES {
            break;
        }
    }
    if seen > limit {
        return Err(Box::new(
            ApiErrorEnvelope::new(
                "payload_too_large",
                format!("request body exceeds {limit} bytes"),
                false,
            )
            .into_response(StatusCode::PAYLOAD_TOO_LARGE),
        ));
    }
    Ok(Bytes::from(buffered))
}

/// Reads a body from someone not yet authenticated: up to `limit` bytes, and refuses a larger
/// one as soon as it shows, without reading the rest (the connection then closes).
pub(crate) async fn read_small_body(body: Body, limit: usize) -> Result<Bytes, Box<Response>> {
    let too_large = || {
        Box::new(
            ApiErrorEnvelope::new(
                "payload_too_large",
                format!("request body exceeds {limit} bytes"),
                false,
            )
            .into_response(StatusCode::PAYLOAD_TOO_LARGE),
        )
    };
    let mut stream = body.into_data_stream();
    let mut buffered = Vec::new();
    while let Some(chunk) = stream.next().await {
        let Ok(chunk) = chunk else {
            return Err(Box::new(
                ApiErrorEnvelope::new("bad_request", "failed to read request body", false)
                    .into_response(StatusCode::BAD_REQUEST),
            ));
        };
        if buffered.len() + chunk.len() > limit {
            return Err(too_large());
        }
        buffered.extend_from_slice(&chunk);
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

    let path = request.uri().path();
    let method = request.method();
    let limiter = match path {
        "/api/chat" => Some(&limiters.chat),
        "/api/runs" if *method == axum::http::Method::POST => Some(&limiters.chat),
        "/api/pair/start" if *method == axum::http::Method::POST => Some(&limiters.pair_start),
        "/api/pair/complete" if *method == axum::http::Method::POST => {
            Some(&limiters.pair_complete)
        }
        "/api/devices/register" if *method == axum::http::Method::POST => {
            Some(&limiters.device_register)
        }
        p if p.starts_with("/api/conversations") => Some(&limiters.conversations),
        _ => None,
    };

    let Some(limiter) = limiter else {
        return next.run(request).await;
    };

    let trusted = state.runtime.trusted_proxies();
    let ip = extract_ip(&request, &trusted);

    match limiter.check(ip) {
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
            let mut resp = ApiErrorEnvelope::new("rate_limited", "rate limit exceeded", true)
                .into_response(StatusCode::TOO_MANY_REQUESTS);
            if let Ok(v) = HeaderValue::from_str(&retry_after_secs.to_string()) {
                resp.headers_mut().insert("Retry-After", v);
            }
            resp
        }
    }
}

/// The address a request counts against. The remote port has already decided it
/// ([`crate::remote::ClientIp`]); on the API port it is the TCP peer, or `X-Forwarded-For` when
/// that peer matches `trusted_proxies` (never otherwise, so a client cannot pick its own).
pub(crate) fn extract_ip(request: &Request, trusted_proxies: &[IpNet]) -> IpAddr {
    if let Some(crate::remote::ClientIp(ip)) = request.extensions().get() {
        return *ip;
    }
    let Some(peer) = request
        .extensions()
        .get::<ConnectInfo<std::net::SocketAddr>>()
    else {
        // The fallback rate-limit bucket cannot establish a trusted proxy connection.
        return std::net::Ipv4Addr::UNSPECIFIED.into();
    };
    let peer_ip = peer.0.ip();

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forwarded_address_requires_a_known_peer_even_when_all_ipv4_proxies_are_trusted() {
        let mut request = Request::new(Body::empty());
        request
            .headers_mut()
            .insert("X-Forwarded-For", HeaderValue::from_static("192.0.2.9"));
        let trusted = ["0.0.0.0/0".parse().unwrap()];
        assert_eq!(
            extract_ip(&request, &trusted),
            std::net::Ipv4Addr::UNSPECIFIED
        );

        request
            .extensions_mut()
            .insert(ConnectInfo(std::net::SocketAddr::from((
                [192, 0, 2, 1],
                443,
            ))));
        assert_eq!(
            extract_ip(&request, &trusted),
            std::net::Ipv4Addr::new(192, 0, 2, 9)
        );
    }

    #[tokio::test]
    async fn read_bounded_body_handles_empty_and_bounded_payloads() {
        let empty = read_bounded_body(Body::empty()).await.expect("empty body");
        assert!(empty.is_empty());

        let small = read_bounded_body(Body::from("hello world"))
            .await
            .expect("small body");
        assert_eq!(small.as_ref(), b"hello world");

        let oversized = vec![b'x'; BODY_MAX_BYTES + 1];
        let err = read_bounded_body(Body::from(oversized))
            .await
            .expect_err("oversized body should fail");
        assert_eq!(err.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[tokio::test]
    async fn a_small_body_is_read_and_a_larger_one_refused() {
        let body = read_small_body(Body::from("hello"), 5).await.expect("fits");
        assert_eq!(body.as_ref(), b"hello");
        let err = read_small_body(Body::from("hello!"), 5)
            .await
            .expect_err("one byte over");
        assert_eq!(err.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }
}
