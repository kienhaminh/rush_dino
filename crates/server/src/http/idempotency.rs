//! Axum middleware enforcing `Idempotency-Key` deduplication on mutating HTTP requests.
use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    Json,
    body::{Body, to_bytes},
    extract::{Request, State},
    http::{HeaderName, HeaderValue, Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    constants::{
        IDEMPOTENCY_KEY_HEADER, IDEMPOTENCY_MAX_KEY_LEN, IDEMPOTENCY_MAX_RESPONSE_BYTES,
        IDEMPOTENCY_REPLAYED_HEADER, MAX_AUTH_BODY_BYTES,
    },
    store::{BeginOutcome, IdempotencyStore, StoredResponse},
};

/// Deduplicates retried mutating requests (`POST`, `PUT`, `PATCH`, `DELETE`) carrying an
/// `Idempotency-Key` header (or JSON `requestId` fallback on `POST`).
///
/// Must run **after** [`super::auth::middleware`] so unauthenticated requests never occupy keys.
pub(crate) async fn middleware(
    State(store): State<Arc<IdempotencyStore>>,
    request: Request,
    next: Next,
) -> Response {
    if !is_mutating(request.method()) {
        return next.run(request).await;
    }

    let header_key = match extract_header_key(request.headers()) {
        Ok(key) => key,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "code": "invalid_idempotency_key",
                    "error": format!("invalid_idempotency_key: {err}"),
                    "retryable": false,
                })),
            )
                .into_response();
        }
    };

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

    let key = match header_key {
        Some(k) => k,
        None => match extract_body_request_id(&parts.method, &body_bytes) {
            Some(k) => k,
            None => {
                let rebuilt = Request::from_parts(parts, Body::from(body_bytes));
                return next.run(rebuilt).await;
            }
        },
    };

    let path_and_query = parts
        .uri
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or_else(|| parts.uri.path());
    let fingerprint = request_fingerprint(parts.method.as_str(), path_and_query, &body_bytes);
    let now_secs = unix_now_secs();

    match store.begin(&key, &fingerprint, now_secs).await {
        Ok(BeginOutcome::Acquired) => {}
        Ok(BeginOutcome::Replayed(stored)) => return build_replayed_response(stored),
        Ok(BeginOutcome::InProgress) => {
            return (
                StatusCode::CONFLICT,
                [(header::RETRY_AFTER, HeaderValue::from_static("1"))],
                Json(json!({
                    "code": "idempotency_in_progress",
                    "error": "idempotency_in_progress: A request with this Idempotency-Key is already in progress",
                    "retryable": true,
                })),
            )
                .into_response();
        }
        Ok(BeginOutcome::Conflict) => {
            return (
                StatusCode::CONFLICT,
                Json(json!({
                    "code": "idempotency_key_conflict",
                    "error": "idempotency_key_conflict: Idempotency-Key was already used with a different request",
                    "retryable": false,
                })),
            )
                .into_response();
        }
        Err(err) => {
            tracing::warn!(error = %err, "idempotency store begin failed; executing request without cache");
            let rebuilt = Request::from_parts(parts, Body::from(body_bytes));
            return next.run(rebuilt).await;
        }
    }

    let mut guard = InFlightGuard::new(Arc::clone(&store), key.clone(), fingerprint.clone());
    let rebuilt = Request::from_parts(parts, Body::from(body_bytes));
    let response = next.run(rebuilt).await;

    let status = response.status();
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let is_sse = content_type
        .as_deref()
        .is_some_and(|ct| ct.to_ascii_lowercase().starts_with("text/event-stream"));

    // Never cache 5xx server errors or SSE streams so transient failures remain safely retryable.
    if status.is_server_error() || is_sse {
        guard.disarm();
        let _ = store.release(&key, &fingerprint).await;
        return response;
    }

    let (resp_parts, resp_body) = response.into_parts();
    match to_bytes(resp_body, IDEMPOTENCY_MAX_RESPONSE_BYTES).await {
        Ok(resp_bytes) => {
            let stored = StoredResponse {
                status_code: status.as_u16(),
                content_type,
                body: resp_bytes.to_vec(),
            };
            if let Err(err) = store
                .complete(&key, &fingerprint, &stored, unix_now_secs())
                .await
            {
                tracing::warn!(error = %err, "failed persisting completed idempotency response");
                let _ = store.release(&key, &fingerprint).await;
            }
            guard.disarm();
            Response::from_parts(resp_parts, Body::from(resp_bytes))
        }
        Err(_) => {
            // Response exceeded cache limit; release lock and return error status cleanly.
            guard.disarm();
            let _ = store.release(&key, &fingerprint).await;
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({
                    "code": "idempotency_response_too_large",
                    "error": "idempotency_response_too_large: Response body exceeded idempotency cache limit",
                    "retryable": false,
                })),
            )
                .into_response()
        }
    }
}

fn is_mutating(method: &Method) -> bool {
    matches!(
        *method,
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    )
}

fn extract_header_key(headers: &axum::http::HeaderMap) -> Result<Option<String>, &'static str> {
    let Some(raw) = headers.get(IDEMPOTENCY_KEY_HEADER) else {
        return Ok(None);
    };
    let text = raw
        .to_str()
        .map_err(|_| "Idempotency-Key header must be valid ASCII")?;
    validate_key(text).map(Some)
}

fn extract_body_request_id(method: &Method, body: &[u8]) -> Option<String> {
    if *method != Method::POST || body.is_empty() {
        return None;
    }
    let parsed: Value = serde_json::from_slice(body).ok()?;
    let raw = parsed.get("requestId").and_then(Value::as_str)?;
    validate_key(raw).ok()
}

fn validate_key(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Idempotency-Key must not be empty");
    }
    if trimmed.len() > IDEMPOTENCY_MAX_KEY_LEN {
        return Err("Idempotency-Key exceeds maximum length of 128 characters");
    }
    if !trimmed.bytes().all(|b| b.is_ascii_graphic() || b == b' ') {
        return Err("Idempotency-Key must contain only printable ASCII characters");
    }
    Ok(trimmed.to_owned())
}

fn request_fingerprint(method: &str, path_and_query: &str, body: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(method.as_bytes());
    hasher.update([0]);
    hasher.update(path_and_query.as_bytes());
    hasher.update([0]);
    hasher.update(body);
    hex::encode(hasher.finalize())
}

fn build_replayed_response(stored: StoredResponse) -> Response {
    let status = StatusCode::from_u16(stored.status_code).unwrap_or(StatusCode::OK);
    let mut builder = Response::builder().status(status).header(
        HeaderName::from_static(IDEMPOTENCY_REPLAYED_HEADER),
        HeaderValue::from_static("true"),
    );
    if let Some(ct) = stored.content_type
        && let Ok(val) = HeaderValue::from_str(&ct)
    {
        builder = builder.header(header::CONTENT_TYPE, val);
    }
    builder
        .body(Body::from(stored.body))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Releases an in-flight lock if the handler future is cancelled or panics before completion.
struct InFlightGuard {
    store: Arc<IdempotencyStore>,
    key: String,
    fingerprint: String,
    armed: bool,
}

impl InFlightGuard {
    fn new(store: Arc<IdempotencyStore>, key: String, fingerprint: String) -> Self {
        Self {
            store,
            key,
            fingerprint,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let store = Arc::clone(&self.store);
        let key = std::mem::take(&mut self.key);
        let fingerprint = std::mem::take(&mut self.fingerprint);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let _ = store.release(&key, &fingerprint).await;
            });
        }
    }
}
