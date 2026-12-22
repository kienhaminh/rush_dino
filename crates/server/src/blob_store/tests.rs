use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use chrono::{TimeZone, Utc};
use tokio::net::TcpListener;
use url::Url;

use super::{
    normalize_blob_key,
    s3::{S3BlobStore, S3Config},
    sigv4::{self, AwsCredentials},
    BlobStore, LocalBlobStore,
};

fn test_creds() -> AwsCredentials {
    AwsCredentials {
        access_key_id: "AKIAIOSFODNN7EXAMPLE".to_owned(),
        secret_access_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".to_owned(),
        session_token: None,
    }
}

#[test]
fn normalize_blob_key_rejects_traversal_and_bad_chars() {
    assert_eq!(
        normalize_blob_key("uploads/a b/file.png").unwrap(),
        "uploads/a b/file.png"
    );
    for bad in [
        "",
        "   ",
        "/abs/path",
        "trailing/",
        "a//b",
        "../secret",
        "a/../b",
        "./a",
        "a\\b",
        "a\0b",
        "a\nb",
    ] {
        assert!(
            normalize_blob_key(bad).is_err(),
            "expected error for `{bad}`"
        );
    }
}

#[test]
fn sigv4_header_and_presign_are_deterministic_and_include_port() {
    let now = Utc.with_ymd_and_hms(2026, 12, 21, 12, 0, 0).unwrap();
    let url = Url::parse("http://127.0.0.1:9000/my-bucket/media/hello%20world.png").unwrap();
    let creds = test_creds();

    let h1 = sigv4::sign_headers(
        "PUT",
        &url,
        "us-east-1",
        &creds,
        sigv4::EMPTY_SHA256,
        &[("content-type", "image/png")],
        now,
    )
    .unwrap();
    let h2 = sigv4::sign_headers(
        "PUT",
        &url,
        "us-east-1",
        &creds,
        sigv4::EMPTY_SHA256,
        &[("content-type", "image/png")],
        now,
    )
    .unwrap();
    assert_eq!(h1.authorization, h2.authorization);
    assert!(h1.authorization.starts_with(
        "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20261221/us-east-1/s3/aws4_request, SignedHeaders=content-type;host;x-amz-content-sha256;x-amz-date, Signature="
    ));
    assert_eq!(h1.amz_date, "20261221T120000Z");

    let no_port = Url::parse("http://127.0.0.1/my-bucket/media/hello%20world.png").unwrap();
    let h_no_port = sigv4::sign_headers(
        "PUT",
        &no_port,
        "us-east-1",
        &creds,
        sigv4::EMPTY_SHA256,
        &[("content-type", "image/png")],
        now,
    )
    .unwrap();
    assert_ne!(h1.authorization, h_no_port.authorization);

    let presigned = sigv4::presign_url("GET", &url, "us-east-1", &creds, 300, now).unwrap();
    let qs: HashMap<_, _> = presigned.query_pairs().into_owned().collect();
    assert_eq!(
        qs.get("X-Amz-Algorithm").map(String::as_str),
        Some("AWS4-HMAC-SHA256")
    );
    assert_eq!(qs.get("X-Amz-Expires").map(String::as_str), Some("300"));
    assert_eq!(
        qs.get("X-Amz-SignedHeaders").map(String::as_str),
        Some("host")
    );
    assert_eq!(
        qs.get("X-Amz-Date").map(String::as_str),
        Some("20261221T120000Z")
    );
    assert!(qs.get("X-Amz-Signature").is_some_and(|s| s.len() == 64));
}

#[tokio::test]
async fn local_blob_store_put_get_delete_lifecycle() {
    let dir = tempfile::tempdir().unwrap();
    let store = LocalBlobStore::new(dir.path().join("blobs"));
    assert_eq!(store.backend_name(), "local");
    assert!(!store.is_remote());

    let meta = store
        .put(
            "uploads/test.png",
            Bytes::from_static(b"png-bytes"),
            "image/png",
        )
        .await
        .unwrap();
    assert_eq!(meta.key, "uploads/test.png");
    assert_eq!(meta.size, 9);
    assert_eq!(meta.content_type, "image/png");
    assert_eq!(meta.sha256, sigv4::sha256_hex(b"png-bytes"));

    let fetched = store.get("uploads/test.png").await.unwrap().unwrap();
    assert_eq!(fetched.bytes.as_ref(), b"png-bytes");
    assert_eq!(fetched.content_type, "image/png");
    assert!(store
        .presign_get("uploads/test.png", Duration::from_secs(60))
        .await
        .unwrap()
        .is_none());

    store.delete("uploads/test.png").await.unwrap();
    assert!(store.get("uploads/test.png").await.unwrap().is_none());
    store.delete("uploads/test.png").await.unwrap();
    assert!(store
        .put("../escape", Bytes::from_static(b"x"), "text/plain")
        .await
        .is_err());
}

#[derive(Default)]
struct MockS3 {
    objects: Mutex<HashMap<String, (Bytes, String)>>,
    last_put_headers: Mutex<Option<(String, String, String)>>,
}

async fn mock_put(
    State(state): State<Arc<MockS3>>,
    Path((bucket, key)): Path<(String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let auth = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let sha = headers
        .get("x-amz-content-sha256")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let ct = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_owned();
    if !auth.starts_with("AWS4-HMAC-SHA256 ") || sha != sigv4::sha256_hex(&body) {
        return StatusCode::FORBIDDEN.into_response();
    }
    *state.last_put_headers.lock().unwrap() = Some((auth, sha, ct.clone()));
    state
        .objects
        .lock()
        .unwrap()
        .insert(format!("{bucket}/{key}"), (body, ct));
    StatusCode::OK.into_response()
}

async fn mock_get(
    State(state): State<Arc<MockS3>>,
    Path((bucket, key)): Path<(String, String)>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let has_header_auth = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("AWS4-HMAC-SHA256 "));
    let has_presign_auth = query
        .get("X-Amz-Algorithm")
        .is_some_and(|v| v == "AWS4-HMAC-SHA256")
        && query.get("X-Amz-Signature").is_some_and(|v| v.len() == 64);
    if !has_header_auth && !has_presign_auth {
        return StatusCode::FORBIDDEN.into_response();
    }
    let full = format!("{bucket}/{key}");
    match state.objects.lock().unwrap().get(&full).cloned() {
        Some((bytes, ct)) => ([(header::CONTENT_TYPE, ct)], bytes).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn mock_delete(
    State(state): State<Arc<MockS3>>,
    Path((bucket, key)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let has_auth = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("AWS4-HMAC-SHA256 "));
    if !has_auth {
        return StatusCode::FORBIDDEN.into_response();
    }
    state
        .objects
        .lock()
        .unwrap()
        .remove(&format!("{bucket}/{key}"));
    StatusCode::NO_CONTENT.into_response()
}

#[tokio::test]
async fn s3_blob_store_round_trip_and_presign_against_mock_server() {
    let mock = Arc::new(MockS3::default());
    let app = Router::new()
        .route(
            "/:bucket/*key",
            get(mock_get).put(mock_put).delete(mock_delete),
        )
        .with_state(mock.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let store = S3BlobStore::new(S3Config {
        bucket: "rushdino-test".to_owned(),
        endpoint: Some(format!("http://{addr}")),
        region: "auto".to_owned(),
        prefix: "media".to_owned(),
        path_style: true,
        credentials: test_creds(),
    })
    .unwrap();
    assert_eq!(store.backend_name(), "s3");
    assert!(store.is_remote());

    let meta = store
        .put(
            "uploads/pic one.png",
            Bytes::from_static(b"hello-s3"),
            "image/png",
        )
        .await
        .unwrap();
    assert_eq!(meta.key, "uploads/pic one.png");
    assert_eq!(meta.size, 8);
    assert!(mock
        .objects
        .lock()
        .unwrap()
        .contains_key("rushdino-test/media/uploads/pic one.png"));

    let (auth, sha, ct) = mock.last_put_headers.lock().unwrap().clone().unwrap();
    assert!(auth.contains("content-type;host;x-amz-content-sha256;x-amz-date"));
    assert_eq!(sha, sigv4::sha256_hex(b"hello-s3"));
    assert_eq!(ct, "image/png");

    let fetched = store.get("uploads/pic one.png").await.unwrap().unwrap();
    assert_eq!(fetched.bytes.as_ref(), b"hello-s3");
    assert_eq!(fetched.content_type, "image/png");
    assert!(store.get("uploads/missing.png").await.unwrap().is_none());

    let presigned = store
        .presign_get("uploads/pic one.png", Duration::from_secs(300))
        .await
        .unwrap()
        .unwrap();
    let resp = reqwest::get(&presigned).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.bytes().await.unwrap().as_ref(), b"hello-s3");

    store.delete("uploads/pic one.png").await.unwrap();
    assert!(store.get("uploads/pic one.png").await.unwrap().is_none());
    store.delete("uploads/pic one.png").await.unwrap();

    server.abort();
}
