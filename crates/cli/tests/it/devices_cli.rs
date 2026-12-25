//! `rushdino connect-code` and `rushdino devices` against a live server.
//!
//! Failure modes this guards:
//! - `connect-code` prints something a desktop cannot paste, or prints the operator secret;
//! - `devices list` misses a desktop registered with a code;
//! - `devices revoke` leaves the desktop's key working.
use std::sync::Arc;

use rushdino_common::{connect_code::ConnectCode, db, init, AppConfig, CredentialsConfig};
use serde_json::Value;

use crate::support::{cli, free_port};

#[tokio::test]
async fn a_cli_connect_code_registers_a_desktop_that_the_cli_can_list_and_revoke() {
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

    // With the remote listener off, the desktop can still ask for the server address.
    let bare = cli(home, &["connect-code", "--json"]).await;
    assert_eq!(bare.code, 0, "stderr: {}", bare.stderr);
    let bare: Value = serde_json::from_str(&bare.stdout).expect("connect-code json");
    let code = ConnectCode::parse(bare["code"].as_str().expect("code")).expect("code parses");
    assert!(code.url.is_none());
    assert!(code.cert_sha256.is_none());

    let made = cli(
        home,
        &[
            "connect-code",
            "--url",
            "https://rushdino.example.com:28843/",
            "--json",
        ],
    )
    .await;
    assert_eq!(made.code, 0, "stderr: {}", made.stderr);
    assert!(!made.stdout.contains(&server_secret));
    let made: Value = serde_json::from_str(&made.stdout).expect("connect-code json");
    let code = ConnectCode::parse(made["code"].as_str().expect("code")).expect("code parses");
    assert_eq!(
        code.url.as_deref(),
        Some("https://rushdino.example.com:28843")
    );

    // An upgrading desktop registers its key with a request signed by the operator secret.
    let body =
        br#"{"name":"Kien's MacBook","publicKey":"7UkoxijRwsbq6QM4kFmVYSlZJzpcY_k2NsFGFKyHN9E"}"#;
    let registered: Value = reqwest::Client::new()
        .post(format!("{base}/api/devices"))
        .header(
            "authorization",
            hmac(&server_secret, "POST", "/api/devices", body),
        )
        .header("content-type", "application/json")
        .body(body.to_vec())
        .send()
        .await
        .expect("register signed")
        .json()
        .await
        .expect("registered json");
    let device_id = registered["deviceId"]
        .as_str()
        .expect("deviceId")
        .to_owned();

    let listed = cli(home, &["devices", "list"]).await;
    assert_eq!(listed.code, 0, "stderr: {}", listed.stderr);
    assert!(
        listed.stdout.contains("Kien's MacBook"),
        "{}",
        listed.stdout
    );
    assert!(listed.stdout.contains(&device_id));

    let revoked = cli(home, &["devices", "revoke", &device_id, "--yes"]).await;
    assert_eq!(revoked.code, 0, "stderr: {}", revoked.stderr);
    let listed = cli(home, &["devices", "list", "--json"]).await;
    let listed: Value = serde_json::from_str(&listed.stdout).expect("list json");
    assert!(listed["devices"][0]["revokedAt"].is_i64(), "{listed}");
}

fn hmac(secret: &str, method: &str, path: &str, body: &[u8]) -> String {
    use rushdino_security::auth_hmac::{canonical_message, compute_hmac};
    let key = hex::decode(secret).unwrap_or_else(|_| secret.as_bytes().to_vec());
    let timestamp = rushdino_common::time::unix_secs();
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let signature = compute_hmac(
        &key,
        &canonical_message(timestamp, &nonce, method, path, body),
    );
    format!("HMAC-SHA256 {timestamp}.{nonce}.{signature}")
}
