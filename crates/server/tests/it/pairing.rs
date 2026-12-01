//! Desktop-only, challenge-bound pairing and API Funnel refusal contracts.
//!
//! Failure modes this guards:
//! - a Tailscale Funnel request (`tailscale-funnel-request`) reaches `/healthz`, `/api/pair/*`, or signed API routes;
//! - an unauthenticated caller lists, approves, or denies pairing requests;
//! - a browser session reaches `/api/pair/*`;
//! - a peer on the same tailnet completes someone else's pairing without `request_secret`;
//! - a completed or denied pairing request can be replayed;
//! - `/api/pair/start` ignores its strict per-IP rate limit.
use std::sync::Arc;

use reqwest::{Method, StatusCode};
use rushdino_common::{db, init, AppConfig, CredentialsConfig};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::support::signed::{OwnedServer, Signed};

async fn serve_home(home: &std::path::Path) -> (OwnedServer, rushdino_server::AppState, String) {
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

#[tokio::test]
async fn funnel_requests_are_refused_on_all_api_routes() {
    let home = tempfile::tempdir().unwrap();
    let (server, _state, secret) = serve_home(home.path()).await;
    let client = reqwest::Client::new();

    for (method, path, body) in [
        (Method::GET, "/healthz", None),
        (
            Method::POST,
            "/api/pair/start",
            Some(json!({
                "deviceName": "MacBook",
                "challengeHash": sha256_hex("desktop-secret-material-at-least-32-bytes")
            })),
        ),
        (
            Method::POST,
            "/api/pair/complete",
            Some(json!({
                "requestId": "rdpr_0",
                "requestSecret": "desktop-secret-material-at-least-32-bytes"
            })),
        ),
    ] {
        let mut req = client
            .request(method.clone(), format!("{}{path}", server.base))
            .header("tailscale-funnel-request", "1");
        if let Some(payload) = body {
            req = req.json(&payload);
        }
        let status = req.send().await.expect("send").status();
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}");
    }

    // Even a validly signed operator request must be refused if it arrives via Funnel.
    let auth = crate::support::signed::authorization(&secret, "GET", "/api/config", b"");
    let status = client
        .get(format!("{}/api/config", server.base))
        .header("tailscale-funnel-request", "1")
        .header("authorization", auth)
        .send()
        .await
        .expect("send signed funnel")
        .status();
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn pairing_requires_operator_auth_to_manage_and_rejects_browser_sessions() {
    let home = tempfile::tempdir().unwrap();
    let (server, state, secret) = serve_home(home.path()).await;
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

    // Browser sessions must never initiate or approve pairing.
    let mut config = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    config.web.enabled = true;
    config.web.port = 3000;
    let (api_app, web_state) = rushdino_server::build_app_with_state(
        Arc::new(config.clone()),
        Arc::new(
            CredentialsConfig::load_from_path(&home.path().join("credentials.toml")).unwrap(),
        ),
        home.path().join("config.toml"),
        home.path().join("credentials.toml"),
        state.pool(),
    )
    .await
    .expect("build web-capable app");
    let web_app = rushdino_server::web_host::router(
        api_app,
        &config.web,
        web_state.browser_sessions.clone(),
    )
    .expect("web router");
    let web_server = OwnedServer::start(web_app).await;
    let api = Signed::new(server.base.clone(), &secret);
    let _ = api;

    let launch_token = web_state.browser_sessions.issue_launch_token();
    let no_redirect = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let launch_resp = no_redirect
        .get(format!("{}/?launch={launch_token}", web_server.base))
        .header("host", "localhost:3000")
        .send()
        .await
        .expect("redeem launch token");
    let location = launch_resp
        .headers()
        .get("location")
        .unwrap()
        .to_str()
        .unwrap();
    let session = location
        .split("#rushdino-session=")
        .nth(1)
        .expect("session fragment")
        .to_owned();

    let browser_start = client
        .post(format!("{}/api/pair/start", web_server.base))
        .header("host", "localhost:3000")
        .header("origin", "http://localhost:3000")
        .header("x-rushdino-session", &session)
        .json(&json!({
            "deviceName": "Browser",
            "challengeHash": sha256_hex("desktop-secret-material-at-least-32-bytes")
        }))
        .send()
        .await
        .expect("browser pair start");
    assert_eq!(browser_start.status(), StatusCode::FORBIDDEN);

    let browser_list = client
        .get(format!("{}/api/pair/requests", web_server.base))
        .header("host", "localhost:3000")
        .header("x-rushdino-session", &session)
        .send()
        .await
        .expect("browser pair list");
    assert_eq!(browser_list.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn desktop_challenge_bound_pairing_handshake_and_deny_and_rate_limit() {
    let home = tempfile::tempdir().unwrap();
    let (server, _state, secret) = serve_home(home.path()).await;
    let client = reqwest::Client::new();
    let api = Signed::new(server.base.clone(), &secret);

    let request_secret = "desktop-generated-ephemeral-secret-32-bytes";
    let start_resp = client
        .post(format!("{}/api/pair/start", server.base))
        .json(&json!({
            "deviceName": "My MacBook",
            "challengeHash": sha256_hex(request_secret),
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
            "requestSecret": "wrong-secret-from-another-machine-on-tailnet",
        }))
        .send()
        .await
        .expect("thief complete");
    assert_eq!(thief_resp.status(), StatusCode::UNAUTHORIZED);

    // Real desktop completes and receives the operator credential once.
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
    let paired_secret = complete_body["apiSecret"]
        .as_str()
        .expect("apiSecret")
        .to_owned();
    assert!(!paired_secret.is_empty());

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

    // The issued credential signs normal operator requests.
    let paired_client = Signed::new(server.base.clone(), &paired_secret);
    let (cfg_status, _) = paired_client.call(Method::GET, "/api/config", None).await;
    assert_eq!(cfg_status, StatusCode::OK);

    // Deny flow: start -> deny -> complete returns 403 -> replay returns 401.
    let deny_secret = "deny-flow-desktop-secret-at-least-32-bytes";
    let deny_start: Value = client
        .post(format!("{}/api/pair/start", server.base))
        .json(&json!({
            "deviceName": "Unknown Box",
            "challengeHash": sha256_hex(deny_secret),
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
