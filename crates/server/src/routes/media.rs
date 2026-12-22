//! Authenticated access to objects stored in the server's `BlobStore`.

use std::time::Duration;

use axum::{
    extract::{Path, State},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use rushdino_common::{AppError, Result};
use serde_json::{json, Value};

use crate::{blob_store::normalize_blob_key, state::AppState};

const PRESIGN_TTL_SECS: u64 = 300;

/// `GET /api/media/blobs/*key` — download a stored media blob through the authenticated server.
pub async fn get_blob(State(state): State<AppState>, Path(key): Path<String>) -> Result<Response> {
    let normalized = normalize_blob_key(&key)?;
    let Some(blob) = state.blob_store().get(&normalized).await? else {
        return Err(AppError::NotFound(format!(
            "media blob `{normalized}` not found"
        )));
    };
    let mut response = (StatusCode::OK, blob.bytes).into_response();
    let headers = response.headers_mut();
    if let Ok(ct) = HeaderValue::from_str(&blob.content_type) {
        headers.insert(header::CONTENT_TYPE, ct);
    }
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=3600"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Ok(response)
}

/// `GET /api/media/presign/*key` — return a short-lived presigned GET URL when S3 storage is active.
pub async fn presign_blob(
    State(state): State<AppState>,
    Path(key): Path<String>,
) -> Result<Json<Value>> {
    let normalized = normalize_blob_key(&key)?;
    let Some(url) = state
        .blob_store()
        .presign_get(&normalized, Duration::from_secs(PRESIGN_TTL_SECS))
        .await?
    else {
        return Err(AppError::Validation(
            "presigned URLs require S3 object storage (`storage.backend = \"s3\"`)".into(),
        ));
    };
    Ok(Json(json!({
        "key": normalized,
        "url": url,
        "expiresInSecs": PRESIGN_TTL_SECS,
    })))
}
