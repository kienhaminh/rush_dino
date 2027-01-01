use sha2::{Digest, Sha256};

use super::*;

#[test]
fn generate_challenge_hashes_request_secret() {
    let (secret_a, hash_a) = generate_challenge();
    let (secret_b, _) = generate_challenge();
    assert_eq!(secret_a.len(), 64);
    assert_eq!(hash_a.len(), 64);
    assert_ne!(secret_a, secret_b);
    assert_eq!(hash_a, hex::encode(Sha256::digest(secret_a.as_bytes())));
}

#[test]
fn format_connection_error_gives_actionable_guidance() {
    let clock = format_connection_error(
        "https://box.example.com",
        "HTTP 401: timestamp out of window",
    );
    assert!(clock.contains("clock"));

    let sig = format_connection_error("https://box.example.com", "HTTP 401: invalid signature");
    assert!(sig.contains("pair"));

    let net = format_connection_error(
        "https://box.example.com",
        "error sending request: connection refused",
    );
    assert!(net.contains("port is open"));
    assert!(net.contains("https://box.example.com"));

    let changed = format_connection_error(
        "https://203.0.113.7:28843",
        "error sending request: invalid peer certificate: certificate changed: the server's certificate does not match the one in the connect code",
    );
    assert!(changed.contains("different certificate"), "{changed}");
    assert!(changed.contains("connect-code"), "{changed}");
}

#[test]
fn check_server_compat_enforces_supported_api_version_range() {
    let health = |value: serde_json::Value| -> HealthResponse {
        serde_json::from_value(value).expect("health")
    };
    assert!(
        check_server_compat(
            &health(serde_json::json!({ "status": "ok", "api_version": 3 })),
            true
        )
        .is_ok()
    );
    // Version 2 signs without the query string.
    let old = check_server_compat(
        &health(serde_json::json!({ "status": "ok", "api_version": 2 })),
        true,
    )
    .unwrap_err();
    assert!(old.contains("Update RushDino on its host"), "{old}");
    let newer = check_server_compat(
        &health(
            serde_json::json!({ "status": "ok", "api_version": 4, "min_client_api_version": 4 }),
        ),
        true,
    )
    .unwrap_err();
    assert!(newer.contains("newer RushDino Desktop"), "{newer}");
}

#[test]
fn a_local_only_credential_prompts_for_a_new_connect_code() {
    let body = r#"{"code":"operator_secret_local_only","error":"Use another connection."}"#;
    let message = format_connection_error("https://box.example.com", &format!("HTTP 401: {body}"));
    assert!(message.contains("rushdino connect-code"), "{message}");
    assert_eq!(extract_server_message(body), Some(message));
}

#[tokio::test]
async fn access_denied_and_a_required_connect_code_have_distinct_guidance() {
    use axum::routing::{get, post};

    let app = axum::Router::new()
        .route("/blocked/healthz", get(|| async { StatusCode::FORBIDDEN }))
        .route(
            "/healthz",
            get(|| async { axum::Json(serde_json::json!({"status": "ok", "api_version": 3})) }),
        )
        .route(
            "/api/pair/start",
            post(|| async { (StatusCode::FORBIDDEN, r#"{"code":"pairing_needs_code"}"#) }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let blocked = check_health(&format!("{url}/blocked")).await.unwrap_err();
    let needs_code = start_pairing(&url, "Laptop").await.unwrap_err();
    server.abort();
    assert!(blocked.contains("HTTP 403"), "{blocked}");
    assert!(needs_code.contains("rushdino connect-code"), "{needs_code}");
}

#[test]
fn a_server_below_the_apps_api_level_is_behind_it() {
    use crate::client::backend::{DESKTOP_API_LEVEL, server_behind_app};
    let health = |value: serde_json::Value| -> HealthResponse {
        serde_json::from_value(value).expect("health")
    };
    // A server from before API levels sends none.
    assert!(server_behind_app(&health(
        serde_json::json!({ "status": "ok", "api_version": 3 })
    )));
    assert!(server_behind_app(&health(
        serde_json::json!({ "status": "ok", "api_level": DESKTOP_API_LEVEL - 1 })
    )));
    assert!(!server_behind_app(&health(
        serde_json::json!({ "status": "ok", "api_level": DESKTOP_API_LEVEL })
    )));
    assert!(!server_behind_app(&health(
        serde_json::json!({ "status": "ok", "api_level": DESKTOP_API_LEVEL + 1 })
    )));
}
