use axum::{
    body::to_bytes,
    http::{Method, StatusCode, header},
};
use rushdino_agent::task::TaskQuery;
use rushdino_common::constants::{IDEMPOTENCY_KEY_HEADER, IDEMPOTENCY_REPLAYED_HEADER};
use rushdino_server::{
    build_router,
    store::{BeginOutcome, IdempotencyStore},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tower::ServiceExt;

use crate::common::{MockModel, signed_request, test_app, text_chunk};

fn signed_with_key(
    method: Method,
    path: &str,
    body: Option<Value>,
    key: &str,
) -> axum::http::Request<axum::body::Body> {
    let mut req = signed_request(method, path, body);
    req.headers_mut()
        .insert(IDEMPOTENCY_KEY_HEADER, key.parse().unwrap());
    req
}

async fn send_raw(
    app: &axum::Router,
    req: axum::http::Request<axum::body::Body>,
) -> (StatusCode, axum::http::HeaderMap, Value) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let body = to_bytes(res.into_body(), 1024 * 1024).await.unwrap();
    let json = serde_json::from_slice(&body).unwrap_or(Value::Null);
    (status, headers, json)
}

fn fingerprint_for(method: &str, path: &str, body: &Value) -> String {
    let bytes = serde_json::to_vec(body).unwrap();
    let mut hasher = Sha256::new();
    hasher.update(method.as_bytes());
    hasher.update([0]);
    hasher.update(path.as_bytes());
    hasher.update([0]);
    hasher.update(&bytes);
    hex::encode(hasher.finalize())
}

#[tokio::test]
async fn replayed_idempotency_key_returns_cached_response_without_duplicating_mutation() {
    let (app, state, _tmp) = test_app(None).await;
    let payload = json!({
        "title": "Build index",
        "scope": "Index workspace files",
        "acceptanceCriteria": "Index written"
    });

    let (status1, headers1, body1) = send_raw(
        &app,
        signed_with_key(
            Method::POST,
            "/api/tasks",
            Some(payload.clone()),
            "task-create-1",
        ),
    )
    .await;
    assert_eq!(status1, StatusCode::OK);
    assert!(headers1.get(IDEMPOTENCY_REPLAYED_HEADER).is_none());

    let (status2, headers2, body2) = send_raw(
        &app,
        signed_with_key(Method::POST, "/api/tasks", Some(payload), "task-create-1"),
    )
    .await;
    assert_eq!(status2, StatusCode::OK);
    assert_eq!(
        headers2
            .get(IDEMPOTENCY_REPLAYED_HEADER)
            .and_then(|v| v.to_str().ok()),
        Some("true")
    );
    assert_eq!(body1, body2);

    // Only one task record must exist in SQLite.
    let tasks = state.tasks.list(TaskQuery::default()).await.unwrap();
    assert_eq!(tasks.len(), 1);
}

#[tokio::test]
async fn reusing_idempotency_key_with_different_payload_or_path_returns_409_conflict() {
    let (app, _state, _tmp) = test_app(None).await;

    let (s1, _, _) = send_raw(
        &app,
        signed_with_key(
            Method::POST,
            "/api/conversations",
            Some(json!({ "title": "First" })),
            "conv-key-1",
        ),
    )
    .await;
    assert_eq!(s1, StatusCode::OK);

    let (s_diff_body, _, body_conflict) = send_raw(
        &app,
        signed_with_key(
            Method::POST,
            "/api/conversations",
            Some(json!({ "title": "Different" })),
            "conv-key-1",
        ),
    )
    .await;
    assert_eq!(s_diff_body, StatusCode::CONFLICT);
    assert_eq!(body_conflict["code"], "idempotency_key_conflict");
    assert_eq!(body_conflict["retryable"], false);

    let (s_diff_path, _, path_conflict) = send_raw(
        &app,
        signed_with_key(
            Method::POST,
            "/api/bots",
            Some(json!({ "title": "First" })),
            "conv-key-1",
        ),
    )
    .await;
    assert_eq!(s_diff_path, StatusCode::CONFLICT);
    assert_eq!(path_conflict["code"], "idempotency_key_conflict");
}

#[tokio::test]
async fn in_flight_lock_returns_retryable_409_and_release_allows_clean_retry() {
    let (app, state, _tmp) = test_app(None).await;
    let payload = json!({ "title": "Queued" });
    let fp = fingerprint_for("POST", "/api/conversations", &payload);

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    assert_eq!(
        state
            .idempotency
            .begin("inflight-key-1", &fp, now)
            .await
            .unwrap(),
        BeginOutcome::Acquired
    );

    let (status, headers, body) = send_raw(
        &app,
        signed_with_key(
            Method::POST,
            "/api/conversations",
            Some(payload.clone()),
            "inflight-key-1",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["code"], "idempotency_in_progress");
    assert_eq!(body["retryable"], true);
    assert_eq!(
        headers
            .get(header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok()),
        Some("1")
    );

    // Releasing the lock (as happens on 5xx or dropped handler) allows the retry to execute.
    state
        .idempotency
        .release("inflight-key-1", &fp)
        .await
        .unwrap();

    let (status_ok, headers_ok, _) = send_raw(
        &app,
        signed_with_key(
            Method::POST,
            "/api/conversations",
            Some(payload),
            "inflight-key-1",
        ),
    )
    .await;
    assert_eq!(status_ok, StatusCode::OK);
    assert!(headers_ok.get(IDEMPOTENCY_REPLAYED_HEADER).is_none());
}

#[tokio::test]
async fn server_5xx_errors_are_never_cached_so_retries_succeed_once_recovered() {
    // Boot without a configured model so POST /api/chat fails with 503 Service Unavailable.
    let (app_down, state_down, _tmp) = test_app(None).await;
    let payload = json!({ "message": "hello" });

    let (status_err, _, _) = send_raw(
        &app_down,
        signed_with_key(
            Method::POST,
            "/api/chat",
            Some(payload.clone()),
            "chat-5xx-1",
        ),
    )
    .await;
    assert!(
        status_err.is_server_error(),
        "expected 5xx when provider is missing, got {status_err}"
    );

    // Re-wire a healthy router sharing the exact same SQLite database (simulating recovery/restart).
    let model = MockModel::new(vec![text_chunk("recovered reply")]);
    let state_up = rushdino_server::AppState::for_test(
        state_down.store.clone(),
        state_down.work_dir.clone(),
        Some(model.clone()),
        crate::common::TEST_SECRET,
    )
    .await
    .unwrap();
    let app_up = build_router(state_up);

    let (status_ok, headers_ok, body_ok) = send_raw(
        &app_up,
        signed_with_key(
            Method::POST,
            "/api/chat",
            Some(payload.clone()),
            "chat-5xx-1",
        ),
    )
    .await;
    assert_eq!(status_ok, StatusCode::OK);
    assert!(headers_ok.get(IDEMPOTENCY_REPLAYED_HEADER).is_none());
    assert_eq!(body_ok["content"], "recovered reply");

    // Replaying the now-succeeded key returns the cached response without calling the model again.
    let (status_replay, headers_replay, body_replay) = send_raw(
        &app_up,
        signed_with_key(Method::POST, "/api/chat", Some(payload), "chat-5xx-1"),
    )
    .await;
    assert_eq!(status_replay, StatusCode::OK);
    assert_eq!(
        headers_replay
            .get(IDEMPOTENCY_REPLAYED_HEADER)
            .and_then(|v| v.to_str().ok()),
        Some("true")
    );
    assert_eq!(body_replay, body_ok);
    assert_eq!(model.recorded_requests().len(), 1);
}

#[tokio::test]
async fn rejects_blank_header_supports_body_request_id_fallback_and_reclaims_stale_locks() {
    let model = MockModel::new(vec![text_chunk("once only")]);
    let (app, state, _tmp) = test_app(Some(model.clone())).await;

    // Blank Idempotency-Key header is rejected with 400 Bad Request.
    let (bad_status, _, bad_body) = send_raw(
        &app,
        signed_with_key(Method::POST, "/api/conversations", Some(json!({})), "   "),
    )
    .await;
    assert_eq!(bad_status, StatusCode::BAD_REQUEST);
    assert_eq!(bad_body["code"], "invalid_idempotency_key");

    // Body `requestId` fallback deduplicates POST /api/chat even without the HTTP header.
    let req_body = json!({ "message": "hi", "requestId": "body-req-42" });
    let (s1, _, b1) = send_raw(
        &app,
        signed_request(Method::POST, "/api/chat", Some(req_body.clone())),
    )
    .await;
    assert_eq!(s1, StatusCode::OK);
    let (s2, h2, b2) = send_raw(
        &app,
        signed_request(Method::POST, "/api/chat", Some(req_body)),
    )
    .await;
    assert_eq!(s2, StatusCode::OK);
    assert_eq!(
        h2.get(IDEMPOTENCY_REPLAYED_HEADER)
            .and_then(|v| v.to_str().ok()),
        Some("true")
    );
    assert_eq!(b1, b2);
    assert_eq!(model.recorded_requests().len(), 1);

    // Crash-abandoned stale in-progress lock is reclaimed after stale window.
    let store = IdempotencyStore::new(state.store.pool().clone());
    assert_eq!(
        store.begin("stale-k", "fp-a", 1_000).await.unwrap(),
        BeginOutcome::Acquired
    );
    assert_eq!(
        store.begin("stale-k", "fp-a", 1_020).await.unwrap(),
        BeginOutcome::InProgress
    );
    assert_eq!(
        store.begin("stale-k", "fp-a", 1_100).await.unwrap(),
        BeginOutcome::Acquired
    );
}
