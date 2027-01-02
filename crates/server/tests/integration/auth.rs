use crate::common::{MockModel, send_json, signed_request, signed_request_with_nonce, test_app};
use axum::{
    body::Body,
    http::{Method, Request, StatusCode, header},
};
use rushdino_common::server_lifetime::home_id;
use tower::ServiceExt;

#[tokio::test]
async fn healthz_hmac_auth_and_home_id_header_contract() {
    let (app, state, _tmp) = test_app(Some(MockModel::new(vec![]))).await;

    // 1. /healthz is unauthenticated and matches Desktop contract.
    let req = Request::builder()
        .method(Method::GET)
        .uri("/healthz")
        .body(Body::empty())
        .unwrap();
    let (status, body) = send_json(&app, req).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ok");
    assert_eq!(body["service"], "rushdino");
    assert_eq!(body["api_version"], rushdino_common::constants::API_VERSION);
    assert_eq!(body["api_level"], rushdino_common::constants::API_LEVEL);
    assert_eq!(body["chat_ready"], true);

    // 2. Protected routes (including /api/security/*) reject missing, invalid, and replayed HMAC.
    for uri in ["/api/conversations", "/api/security/grants"] {
        let missing = Request::builder()
            .method(Method::GET)
            .uri(uri)
            .body(Body::empty())
            .unwrap();
        let (status, _) = send_json(&app, missing).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
    }

    let invalid = Request::builder()
        .method(Method::GET)
        .uri("/api/conversations")
        .header(header::AUTHORIZATION, "HMAC-SHA256 1.bad.deadbeef")
        .body(Body::empty())
        .unwrap();
    let (status, _) = send_json(&app, invalid).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let first = signed_request_with_nonce(Method::GET, "/api/conversations", None, "nonce-once");
    let (status, _) = send_json(&app, first).await;
    assert_eq!(status, StatusCode::OK);

    let replay = signed_request_with_nonce(Method::GET, "/api/conversations", None, "nonce-once");
    let (status, _) = send_json(&app, replay).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // 3. GET /api/config includes x-rushdino-home-id header for Desktop verification.
    let res = app
        .clone()
        .oneshot(signed_request(Method::GET, "/api/config", None))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let expected = home_id(&state.providers.config().data_dir).unwrap();
    let actual = res
        .headers()
        .get("x-rushdino-home-id")
        .and_then(|v| v.to_str().ok());
    assert_eq!(actual, Some(expected.as_str()));
}
