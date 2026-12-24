//! Challenge-bound desktop pairing and the local API access boundary.
//!
//! Failure modes this guards:
//! - a request forwarded by a loopback proxy inherits local privileges;
//! - an unauthenticated caller lists, approves, or denies pairing requests;
//! - another device completes someone else's pairing without `request_secret`;
//! - a completed or denied pairing request can be replayed;
//! - `/api/pair/start` ignores its strict per-IP rate limit;
//! - pairing hands out the operator secret instead of registering the desktop's own key;
//! - a desktop from before device keys starts a pairing that cannot finish.
use std::sync::Arc;

use ed25519_dalek::SigningKey;
use reqwest::{Method, StatusCode};
use rushdino_common::{db, init, AppConfig, CredentialsConfig};
use rushdino_security::device_auth;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::support::signed::{OwnedServer, Signed};

pub(crate) async fn serve_home(
    home: &std::path::Path,
) -> (OwnedServer, rushdino_server::AppState, String) {
    init::ensure_rushdino_dir_at(home).expect("init home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
    config.data_dir = home.to_path_buf();
    config.db_path = home.join("data.db");
    let credentials =
        CredentialsConfig::load_from_path(&home.join("credentials.toml")).expect("credentials");
    let pool = Arc::new(
        db::open_and_migrate(&config.db_path)
            .await
            .expect("database"),
    );
    let (app, state) = rushdino_server::build_app_with_state(
        Arc::new(config),
        Arc::new(credentials),
        home.join("config.toml"),
        home.join("credentials.toml"),
        pool,
    )
    .await
    .expect("build app");
    let secret = CredentialsConfig::load_from_path(&home.join("credentials.toml"))
        .expect("reload credentials")
        .api_secret()
        .expect("api secret generated")
        .to_owned();
    (OwnedServer::start(app).await, state, secret)
}

fn sha256_hex(secret: &str) -> String {
    hex::encode(Sha256::digest(secret.as_bytes()))
}

pub(crate) fn device_key(seed: u8) -> (SigningKey, String) {
    let key = SigningKey::from_bytes(&[seed; 32]);
    let public = device_auth::encode_public_key(&key.verifying_key());
    (key, public)
}

/// A GET signed by a device key, as RushDino Desktop sends it.
pub(crate) async fn device_get(
    base: &str,
    key: &SigningKey,
    device_id: &str,
    path: &str,
) -> StatusCode {
    let auth = device_auth::device_authorization(
        key,
        device_id,
        "GET",
        path,
        b"",
        rushdino_common::time::unix_secs(),
        &uuid::Uuid::new_v4().simple().to_string(),
    );
    reqwest::Client::new()
        .get(format!("{base}{path}"))
        .header("authorization", auth)
        .send()
        .await
        .expect("device request")
        .status()
}

#[tokio::test]
async fn forwarded_requests_on_the_api_port_do_not_get_local_privileges() {
    let home = tempfile::tempdir().unwrap();
    let (server, _state, secret) = serve_home(home.path()).await;
    let client = reqwest::Client::new();

    let health: Value = client
        .get(format!("{}/healthz", server.base))
        .header("via", "1.1 proxy.example.com")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["service"], "rushdino");
    assert!(health.get("version").is_none());

    // Even a claimed loopback address cannot grant access to the local pairing flow.
    for (header, value) in [
        ("forwarded", "for=127.0.0.1"),
        ("x-real-ip", "127.0.0.1"),
        ("x-forwarded-for", "198.51.100.7"),
        ("x-forwarded-proto", "https"),
    ] {
        for path in ["/api/pair/start", "/api/pair/complete"] {
            let response = client
                .post(format!("{}{path}", server.base))
                .header(header, value)
                .json(&json!({}))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{header} {path}");
            let error: Value = response.json().await.unwrap();
            assert_eq!(error["code"], "pairing_needs_code");
        }
    }

    let auth = crate::support::signed::authorization(&secret, "GET", "/api/config", b"");
    let response = client
        .get(format!("{}/api/config", server.base))
        .header("x-forwarded-host", "my-server.example.com")
        .header("authorization", auth)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let error: Value = response.json().await.unwrap();
    assert_eq!(error["code"], "operator_secret_local_only");
}

#[tokio::test]
async fn pairing_requires_operator_auth_to_manage() {
    let home = tempfile::tempdir().unwrap();
    let (server, _state, _secret) = serve_home(home.path()).await;
    let client = reqwest::Client::new();

    for (method, path, body) in [
        (Method::GET, "/api/pair/requests", None),
        (
            Method::POST,
            "/api/pair/approve",
            Some(json!({ "code": "234-567" })),
        ),
        (
            Method::POST,
            "/api/pair/deny",
            Some(json!({ "code": "234-567" })),
        ),
    ] {
        let mut req = client.request(method.clone(), format!("{}{path}", server.base));
        if let Some(payload) = body {
            req = req.json(&payload);
        }
        assert_eq!(
            req.send().await.expect("send").status(),
            StatusCode::UNAUTHORIZED,
            "unauthenticated {method} {path}"
        );
    }
}

#[tokio::test]
async fn desktop_challenge_bound_pairing_handshake_and_deny_and_rate_limit() {
    let home = tempfile::tempdir().unwrap();
    let (server, _state, secret) = serve_home(home.path()).await;
    let client = reqwest::Client::new();
    let api = Signed::new(server.base.clone(), &secret);

    let request_secret = "desktop-generated-ephemeral-secret-32-bytes";
    let (desktop_key, desktop_public) = device_key(3);

    // A desktop from before device keys is told to update instead of getting the secret later.
    let old_desktop = client
        .post(format!("{}/api/pair/start", server.base))
        .json(&json!({
            "deviceName": "Old Desktop",
            "challengeHash": sha256_hex(request_secret),
        }))
        .send()
        .await
        .expect("old desktop start");
    assert_eq!(old_desktop.status(), StatusCode::BAD_REQUEST);
    let old_body: Value = old_desktop.json().await.unwrap();
    assert_eq!(old_body["code"], "desktop_update_required");

    let start_resp = client
        .post(format!("{}/api/pair/start", server.base))
        .json(&json!({
            "deviceName": "My MacBook",
            "challengeHash": sha256_hex(request_secret),
            "publicKey": desktop_public,
        }))
        .send()
        .await
        .expect("pair start");
    assert_eq!(start_resp.status(), StatusCode::OK);
    let started: Value = start_resp.json().await.expect("start json");
    let request_id = started["requestId"].as_str().expect("requestId").to_owned();
    let code = started["code"].as_str().expect("code").to_owned();
    assert!(started.get("apiSecret").is_none());

    // Pending before operator approves.
    let pending_resp = client
        .post(format!("{}/api/pair/complete", server.base))
        .json(&json!({
            "requestId": request_id,
            "requestSecret": request_secret,
        }))
        .send()
        .await
        .expect("pending complete");
    assert_eq!(pending_resp.status(), StatusCode::ACCEPTED);
    let pending_body: Value = pending_resp.json().await.unwrap();
    assert_eq!(pending_body["status"], "pending");
    assert!(pending_body.get("apiSecret").is_none());

    // Operator lists pending requests (never includes challengeHash).
    let (list_status, list_body) = api.call(Method::GET, "/api/pair/requests", None).await;
    assert_eq!(list_status, StatusCode::OK);
    let requests = list_body["requests"].as_array().expect("requests array");
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["code"], code);
    assert_eq!(requests[0]["deviceName"], "My MacBook");
    assert!(requests[0].get("challengeHash").is_none());

    // Operator approves using lowercase code without hyphen.
    let compact_code = code.replace('-', "").to_ascii_lowercase();
    let (approve_status, approve_body) = api
        .call(
            Method::POST,
            "/api/pair/approve",
            Some(json!({ "code": compact_code })),
        )
        .await;
    assert_eq!(approve_status, StatusCode::OK);
    assert_eq!(approve_body["status"], "approved");

    // Wrong requestSecret cannot steal the secret even after approval, and does not consume.
    let thief_resp = client
        .post(format!("{}/api/pair/complete", server.base))
        .json(&json!({
            "requestId": request_id,
            "requestSecret": "wrong-secret-from-another-computer",
        }))
        .send()
        .await
        .expect("thief complete");
    assert_eq!(thief_resp.status(), StatusCode::UNAUTHORIZED);
    let thief_body: Value = thief_resp.json().await.unwrap();
    assert_eq!(thief_body["code"], "pairing_unauthorized");
    assert_eq!(thief_body["retryable"], false);

    // The real desktop completes once: its own key is registered, no secret is handed out.
    let complete_resp = client
        .post(format!("{}/api/pair/complete", server.base))
        .json(&json!({
            "requestId": request_id,
            "requestSecret": request_secret,
        }))
        .send()
        .await
        .expect("complete");
    assert_eq!(complete_resp.status(), StatusCode::OK);
    let complete_body: Value = complete_resp.json().await.unwrap();
    assert_eq!(complete_body["status"], "approved");
    assert!(complete_body.get("apiSecret").is_none(), "{complete_body}");
    let device_id = complete_body["deviceId"]
        .as_str()
        .expect("deviceId")
        .to_owned();

    // Replay of complete fails.
    let replay_resp = client
        .post(format!("{}/api/pair/complete", server.base))
        .json(&json!({
            "requestId": request_id,
            "requestSecret": request_secret,
        }))
        .send()
        .await
        .expect("replay complete");
    assert_eq!(replay_resp.status(), StatusCode::UNAUTHORIZED);

    // The registered key signs normal operator requests; another key under its id does not.
    assert_eq!(
        device_get(&server.base, &desktop_key, &device_id, "/api/config").await,
        StatusCode::OK
    );
    assert_eq!(
        device_get(&server.base, &device_key(4).0, &device_id, "/api/config").await,
        StatusCode::UNAUTHORIZED
    );

    // Deny flow: start -> deny -> complete returns 403 -> replay returns 401.
    let deny_secret = "deny-flow-desktop-secret-at-least-32-bytes";
    let deny_start: Value = client
        .post(format!("{}/api/pair/start", server.base))
        .json(&json!({
            "deviceName": "Unknown Box",
            "challengeHash": sha256_hex(deny_secret),
            "publicKey": device_key(5).1,
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let deny_code = deny_start["code"].as_str().unwrap();
    let deny_id = deny_start["requestId"].as_str().unwrap();
    let (deny_status, _) = api
        .call(
            Method::POST,
            "/api/pair/deny",
            Some(json!({ "code": deny_code })),
        )
        .await;
    assert_eq!(deny_status, StatusCode::OK);
    let denied_complete = client
        .post(format!("{}/api/pair/complete", server.base))
        .json(&json!({
            "requestId": deny_id,
            "requestSecret": deny_secret,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(denied_complete.status(), StatusCode::FORBIDDEN);
    let denied_body: Value = denied_complete.json().await.unwrap();
    assert_eq!(denied_body["code"], "pairing_denied");
    assert_eq!(denied_body["retryable"], false);
    let denied_replay = client
        .post(format!("{}/api/pair/complete", server.base))
        .json(&json!({
            "requestId": deny_id,
            "requestSecret": deny_secret,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(denied_replay.status(), StatusCode::UNAUTHORIZED);

    // Burst rate limit (5/min, burst 5) on /api/pair/start eventually rejects with 429.
    let mut got_rate_limited = false;
    for idx in 0..8 {
        let resp = client
            .post(format!("{}/api/pair/start", server.base))
            .json(&json!({
                "deviceName": format!("Flood {idx}"),
                "challengeHash": sha256_hex(&format!("flood-secret-{idx}-padding-to-32-bytes")),
                "publicKey": device_key(6).1,
            }))
            .send()
            .await
            .unwrap();
        if resp.status() == StatusCode::TOO_MANY_REQUESTS {
            got_rate_limited = true;
            break;
        }
    }
    assert!(got_rate_limited, "expected /api/pair/start rate limit 429");
}
