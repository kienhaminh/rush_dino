//! Desktops with their own device key: connect codes, registration, listing, renaming, revoking.
//!
//! Failure modes this guards:
//! - a connect code registers a second device, or keeps working after a newer one is made;
//! - registering needs no proof that the caller holds the private key;
//! - a revoked device keeps signing requests;
//! - a desktop holding the operator secret cannot move to its own key;
//! - device routes are reachable without a signature.
use reqwest::{Method, StatusCode};
use rushdino_security::device_auth;
use serde_json::{json, Value};

use super::pairing::{device_get, device_key, serve_home};
use crate::support::signed::Signed;

async fn register(base: &str, code: &str, name: &str, seed: u8) -> (StatusCode, Value) {
    let (key, public) = device_key(seed);
    let token = rushdino_common::connect_code::ConnectCode::parse(code)
        .expect("code parses")
        .token;
    let response = reqwest::Client::new()
        .post(format!("{base}/api/devices/register"))
        .json(&json!({
            "connectCode": code,
            "deviceName": name,
            "publicKey": public,
            "signature": device_auth::sign_registration(&key, &token),
        }))
        .send()
        .await
        .expect("register");
    let status = response.status();
    (status, response.json().await.unwrap_or(Value::Null))
}

#[tokio::test]
async fn a_connect_code_from_the_cli_registers_one_desktop() {
    let home = tempfile::tempdir().unwrap();
    let (server, _state, secret) = serve_home(home.path()).await;
    let cli = Signed::new(server.base.clone(), &secret);

    let (status, made) = cli
        .call(Method::POST, "/api/devices/connect-codes", Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_eq!(made["expiresInSecs"], 900);
    let token = made["token"].as_str().unwrap().to_owned();
    // The desktop may paste the whole rdc1 code.
    let code = rushdino_common::connect_code::ConnectCode {
        url: Some(server.base.clone()),
        token: token.clone(),
        cert_sha256: None,
    }
    .encode();

    // A proof signed by another key is refused and does not use the code up.
    let (key, public) = device_key(1);
    let forged = reqwest::Client::new()
        .post(format!("{}/api/devices/register", server.base))
        .json(&json!({
            "connectCode": code,
            "deviceName": "Forged",
            "publicKey": public,
            "signature": device_auth::sign_registration(&device_key(2).0, &token),
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(forged.status(), StatusCode::BAD_REQUEST);

    let (status, registered) = register(&server.base, &code, "Kien's MacBook", 1).await;
    assert_eq!(status, StatusCode::CREATED, "{registered}");
    let device_id = registered["deviceId"].as_str().unwrap().to_owned();
    assert_eq!(registered["apiVersion"], 3);
    assert!(registered.get("apiSecret").is_none());

    // Retrying a lost response with the same key recovers the same registration.
    let (status, recovered) = register(&server.base, &token, "Kien's MacBook", 1).await;
    assert_eq!(status, StatusCode::CREATED, "{recovered}");
    assert_eq!(recovered["deviceId"], device_id);

    let (status, again) = register(&server.base, &token, "Second", 3).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{again}");
    assert_eq!(again["code"], "connect_code_invalid");

    assert_eq!(
        device_get(&server.base, &key, &device_id, "/api/config").await,
        StatusCode::OK
    );
    let listed = signed_by_device(&server.base, &key, &device_id, "GET", "/api/devices", b"").await;
    let devices = listed["devices"].as_array().unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0]["name"], "Kien's MacBook");
    assert_eq!(devices[0]["current"], true);
}

#[tokio::test]
async fn a_newer_code_retires_the_older_one() {
    let home = tempfile::tempdir().unwrap();
    let (server, _state, secret) = serve_home(home.path()).await;
    let cli = Signed::new(server.base.clone(), &secret);
    let (_, first) = cli
        .call(Method::POST, "/api/devices/connect-codes", Some(json!({})))
        .await;
    let (_, second) = cli
        .call(Method::POST, "/api/devices/connect-codes", Some(json!({})))
        .await;
    let (status, _) = register(&server.base, first["token"].as_str().unwrap(), "Old", 1).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = register(&server.base, second["token"].as_str().unwrap(), "New", 2).await;
    assert_eq!(status, StatusCode::CREATED);
}

#[tokio::test]
async fn a_revoked_desktop_is_locked_out_and_renames_stick() {
    let home = tempfile::tempdir().unwrap();
    let (server, _state, secret) = serve_home(home.path()).await;
    let cli = Signed::new(server.base.clone(), &secret);

    // A desktop that still holds the operator secret moves to its own key.
    let (key, public) = device_key(7);
    let (status, moved) = cli
        .call(
            Method::POST,
            "/api/devices",
            Some(json!({ "name": "Upgraded desktop", "publicKey": public })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{moved}");
    let device_id = moved["deviceId"].as_str().unwrap().to_owned();
    assert_eq!(
        device_get(&server.base, &key, &device_id, "/api/config").await,
        StatusCode::OK
    );

    let (status, renamed) = cli
        .call(
            Method::PATCH,
            &format!("/api/devices/{device_id}"),
            Some(json!({ "name": "Office iMac" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{renamed}");
    assert_eq!(renamed["name"], "Office iMac");

    let (status, revoked) = cli
        .call(
            Method::POST,
            &format!("/api/devices/{device_id}/revoke"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{revoked}");
    assert!(revoked["revokedAt"].is_i64());

    let auth = device_auth::device_authorization(
        &key,
        &device_id,
        "GET",
        "/api/config",
        b"",
        rushdino_common::time::unix_secs(),
        "after-revoke",
    );
    let response = reqwest::Client::new()
        .get(format!("{}/api/config", server.base))
        .header("authorization", auth)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["code"], "device_unknown");
}

#[tokio::test]
async fn device_routes_need_a_signature_and_health_reports_the_api() {
    let home = tempfile::tempdir().unwrap();
    let (server, _state, _secret) = serve_home(home.path()).await;
    let client = reqwest::Client::new();
    for (method, path) in [
        (Method::GET, "/api/devices"),
        (Method::POST, "/api/devices"),
        (Method::POST, "/api/devices/connect-codes"),
        (Method::PATCH, "/api/devices/dev_00000000000000000000"),
        (Method::POST, "/api/devices/dev_00000000000000000000/revoke"),
    ] {
        let status = client
            .request(method.clone(), format!("{}{path}", server.base))
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
    }
    let health: Value = client
        .get(format!("{}/healthz", server.base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["service"], "rushdino");
    assert_eq!(health["api_version"], 3);
    assert_eq!(health["min_client_api_version"], 3);
    // Before it signs, a desktop learns the level of what the server offers.
    assert!(
        health["api_level"].as_u64().is_some_and(|level| level >= 1),
        "{health}"
    );
}

async fn signed_by_device(
    base: &str,
    key: &ed25519_dalek::SigningKey,
    device_id: &str,
    method: &str,
    path: &str,
    body: &[u8],
) -> Value {
    let auth = device_auth::device_authorization(
        key,
        device_id,
        method,
        path,
        body,
        rushdino_common::time::unix_secs(),
        &uuid::Uuid::new_v4().simple().to_string(),
    );
    reqwest::Client::new()
        .request(method.parse().unwrap(), format!("{base}{path}"))
        .header("authorization", auth)
        .body(body.to_vec())
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}
