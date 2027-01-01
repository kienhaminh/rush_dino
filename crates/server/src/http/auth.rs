//! Operator HMAC authentication middleware for Desktop and CLI requests.
use std::{
    path::Path,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    Json,
    body::{Body, to_bytes},
    extract::{Request, State},
    http::{StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use rushdino_common::security::hmac::{NonceCache, verify_request};
use rushdino_common::{CredentialsConfig, Result};
use serde_json::json;

use crate::constants::MAX_AUTH_BODY_BYTES;

/// Operator HMAC secret and replay nonce cache.
pub struct HmacAuth {
    secret: Vec<u8>,
    nonce_cache: Arc<NonceCache>,
}

impl HmacAuth {
    pub fn new(secret: Vec<u8>) -> Self {
        Self {
            secret,
            nonce_cache: Arc::new(NonceCache::new()),
        }
    }

    pub fn secret(&self) -> &[u8] {
        &self.secret
    }
}

/// Resolves the HMAC secret from an explicit override or `credentials.toml`.
pub fn resolve_secret(
    supplied: Option<String>,
    credentials: &CredentialsConfig,
    credentials_path: &Path,
) -> Result<Vec<u8>> {
    let raw = match supplied
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
    {
        Some(secret) => secret,
        None => match credentials.api_secret() {
            Some(secret) => secret.to_owned(),
            None => CredentialsConfig::ensure_api_secret_at(credentials_path)?,
        },
    };
    Ok(decode_secret(&raw))
}

pub fn decode_secret(raw: &str) -> Vec<u8> {
    hex::decode(raw.trim()).unwrap_or_else(|_| raw.trim().as_bytes().to_vec())
}

/// Verifies Operator HMAC signatures on all routes except `GET /healthz`.
pub async fn middleware(
    State(auth): State<Arc<HmacAuth>>,
    request: Request,
    next: Next,
) -> Response {
    if request.uri().path() == "/healthz" {
        return next.run(request).await;
    }

    let (parts, body) = request.into_parts();
    let body_bytes = match to_bytes(body, MAX_AUTH_BODY_BYTES).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return (
                StatusCode::PAYLOAD_TOO_LARGE,
                Json(json!({ "error": "request body too large" })),
            )
                .into_response();
        }
    };

    let auth_header = parts
        .headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let path_and_query = parts
        .uri
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or_else(|| parts.uri.path());

    let now_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();

    if let Err(err) = verify_request(
        auth_header,
        now_unix,
        parts.method.as_str(),
        path_and_query,
        &body_bytes,
        auth.secret(),
        &auth.nonce_cache,
    ) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response();
    }

    let rebuilt = Request::from_parts(parts, Body::from(body_bytes));
    next.run(rebuilt).await
}
