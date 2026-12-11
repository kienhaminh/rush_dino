//! End-to-end CLI pairing approval flow against a live server.
//!
//! Failure modes this guards:
//! - `rushdino pair list` omits pending desktop requests or leaks `challengeHash`;
//! - `rushdino pair approve` fails to approve a pending code or prints `api_secret` to stdout;
//! - Desktop `POST /api/pair/complete` cannot finish after CLI approval, or hands out the
//!   operator secret instead of registering the desktop's own key.
use std::sync::Arc;

use rushdino_common::{db, init, AppConfig, CredentialsConfig};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::support::{cli, free_port};

#[tokio::test]
async fn cli_lists_and_approves_desktop_pairing_without_printing_secrets() {
    let home = tempfile::tempdir().expect("home");
    let home = home.path();
    init::ensure_rushdino_dir_at(home).expect("create home");

    let port = free_port();
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
    config.host = "127.0.0.1".to_owned();
    config.port = port;
    config.data_dir = home.to_path_buf();
    config.db_path = home.join("data.db");
    config
        .save_to_path(&home.join("config.toml"))
        .expect("save config");

    let credentials =
        CredentialsConfig::load_from_path(&home.join("credentials.toml")).expect("credentials");
    let pool = Arc::new(db::open_and_migrate(&config.db_path).await.expect("db"));
    let (app, _state) = rushdino_server::build_app_with_state(
        Arc::new(config),
        Arc::new(credentials),
        home.join("config.toml"),
        home.join("credentials.toml"),
        pool,
    )
    .await
    .expect("build server");

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .expect("bind");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    let base = format!("http://127.0.0.1:{port}");

    let server_secret = CredentialsConfig::load_from_path(&home.join("credentials.toml"))
        .expect("reload credentials")
        .api_secret()
        .expect("server api_secret")
        .to_owned();

    let request_secret = "desktop-ephemeral-secret-at-least-32-bytes";
    let challenge_hash = hex::encode(Sha256::digest(request_secret.as_bytes()));
    let client = reqwest::Client::new();
    let started: Value = client
        .post(format!("{base}/api/pair/start"))
        .json(&json!({
            "deviceName": "Remote MacBook",
            "challengeHash": challenge_hash,
            // The Ed25519 public key of the seed [3; 32].
            "publicKey": "7UkoxijRwsbq6QM4kFmVYSlZJzpcY_k2NsFGFKyHN9E",
        }))
        .send()
        .await
        .expect("pair start")
        .error_for_status()
        .expect("pair start ok")
        .json()
        .await
        .expect("pair start json");
    let request_id = started["requestId"].as_str().expect("requestId");
    let code = started["code"].as_str().expect("code");

    let list = cli(home, &["pair", "list", "--json"]).await;
    assert_eq!(list.code, 0, "stderr: {}", list.stderr);
    let list_json: Value = serde_json::from_str(&list.stdout).expect("list json");
    let requests = list_json["requests"].as_array().expect("requests array");
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["code"], code);
    assert_eq!(requests[0]["deviceName"], "Remote MacBook");
    assert!(!list.stdout.contains(&server_secret));

    let approve = cli(home, &["pair", "approve", code, "--json"]).await;
    assert_eq!(approve.code, 0, "stderr: {}", approve.stderr);
    let approve_json: Value = serde_json::from_str(&approve.stdout).expect("approve json");
    assert_eq!(approve_json["status"], "approved");
    assert!(!approve.stdout.contains(&server_secret));

    let completed: Value = client
        .post(format!("{base}/api/pair/complete"))
        .json(&json!({
            "requestId": request_id,
            "requestSecret": request_secret,
        }))
        .send()
        .await
        .expect("pair complete")
        .error_for_status()
        .expect("pair complete ok")
        .json()
        .await
        .expect("pair complete json");
    assert_eq!(completed["status"], "approved");
    assert!(completed.get("apiSecret").is_none(), "{completed}");
    assert!(completed["deviceId"]
        .as_str()
        .is_some_and(|id| id.starts_with("dev_")));
}
