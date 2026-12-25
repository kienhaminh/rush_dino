//! Desktops on other computers reach the remote port over HTTPS with a registered device key.
//!
//! Failure modes this guards:
//! - the remote port serves a certificate other than the one whose pin goes in connect codes;
//! - the operator secret, or pairing without a code, works from another computer;
//! - an unsigned `/healthz` from another computer tells more than a desktop needs to connect;
//! - a signature that leaves out the query string is accepted (API version 3 signs it);
//! - an address that keeps sending bad signatures is never shut out, or the shutting out
//!   reaches the server's own computer;
//! - an unsigned stranger can make the server buffer a large body.
use std::{net::SocketAddr, sync::Arc};

use reqwest::{Method, StatusCode};
use rushdino_common::{
    config::{RemoteConfig, RemoteMode},
    db, init, security_log, AppConfig, CredentialsConfig,
};
use rushdino_security::{device_auth, tls_pin};
use serde_json::{json, Value};

use super::pairing::device_key;
use crate::support::signed::{authorization, OwnedServer, Signed};

struct RemoteServer {
    local: OwnedServer,
    state: rushdino_server::AppState,
    secret: String,
    /// `https://127.0.0.1:<port>`
    remote: String,
    _stop: tokio::sync::oneshot::Sender<()>,
}

async fn serve_with_remote_port(home: &std::path::Path) -> RemoteServer {
    init::ensure_rushdino_dir_at(home).expect("init home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
    config.data_dir = home.to_path_buf();
    config.db_path = home.join("data.db");
    config.remote = RemoteConfig {
        mode: RemoteMode::Tls,
        host: "127.0.0.1".to_owned(),
        port: 0,
        public_url: Some("https://rushdino.test:28843".to_owned()),
        ..RemoteConfig::default()
    };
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
    let (addr, stop): (SocketAddr, _) =
        rushdino_server::serve_remote_port_for_tests(&state, app.clone())
            .await
            .expect("bind the remote port")
            .expect("the remote port is on");
    let secret = CredentialsConfig::load_from_path(&home.join("credentials.toml"))
        .expect("reload credentials")
        .api_secret()
        .expect("api secret generated")
        .to_owned();
    RemoteServer {
        local: OwnedServer::start(app).await,
        state,
        secret,
        remote: format!("https://{addr}"),
        _stop: stop,
    }
}

/// A client that takes any certificate and reports the one it got, so the test checks the pin.
fn remote_client() -> reqwest::Client {
    reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .tls_info(true)
        .build()
        .expect("client")
}

fn served_pin(response: &reqwest::Response) -> Option<String> {
    let info = response.extensions().get::<reqwest::tls::TlsInfo>()?;
    tls_pin::certificate_pin(info.peer_certificate()?)
}

async fn device_call(
    base: &str,
    key: &ed25519_dalek::SigningKey,
    device_id: &str,
    method: Method,
    signed_path: &str,
    sent_path: &str,
) -> (StatusCode, Value) {
    let auth = device_auth::device_authorization(
        key,
        device_id,
        method.as_str(),
        signed_path,
        b"",
        rushdino_common::time::unix_secs(),
        &uuid::Uuid::new_v4().simple().to_string(),
    );
    let response = remote_client()
        .request(method, format!("{base}{sent_path}"))
        .header("authorization", auth)
        .send()
        .await
        .expect("device request");
    let status = response.status();
    (status, response.json().await.unwrap_or(Value::Null))
}

/// Makes a connect code on the server's own computer and registers device `seed` with it over
/// the remote port.
async fn register_over_remote(server: &RemoteServer, seed: u8) -> (String, Value) {
    let cli = Signed::new(server.local.base.clone(), &server.secret);
    let made = cli.post("/api/devices/connect-codes", json!({})).await;
    let token = made["token"].as_str().unwrap().to_owned();
    let (key, public) = device_key(seed);
    let response = remote_client()
        .post(format!("{}/api/devices/register", server.remote))
        .json(&json!({
            "connectCode": token,
            "deviceName": "Laptop",
            "publicKey": public,
            "signature": device_auth::sign_registration(&key, &token),
        }))
        .send()
        .await
        .expect("register");
    assert_eq!(response.status(), StatusCode::CREATED);
    let registered: Value = response.json().await.unwrap();
    (registered["deviceId"].as_str().unwrap().to_owned(), made)
}

#[tokio::test]
async fn the_remote_port_serves_the_pinned_certificate_and_takes_only_device_signatures() {
    let home = tempfile::tempdir().unwrap();
    let server = serve_with_remote_port(home.path()).await;

    // An unsigned health check learns only what connecting needs, over the pinned certificate.
    let health = remote_client()
        .get(format!("{}/healthz", server.remote))
        .send()
        .await
        .expect("health");
    let pin = served_pin(&health).expect("a certificate the pin covers");
    let health: Value = health.json().await.unwrap();
    assert_eq!(health["service"], "rushdino");
    assert_eq!(health["api_version"], 3);
    // The level of what the server offers: a desktop checks it before it shows any data.
    assert!(
        health["api_level"].as_u64().is_some_and(|level| level >= 1),
        "{health}"
    );
    assert!(health.get("version").is_none(), "{health}");
    assert!(health.get("provider").is_none(), "{health}");

    // A code made on the server's own computer carries the remote address and that pin.
    let (device_id, made) = register_over_remote(&server, 7).await;
    assert_eq!(made["url"], "https://rushdino.test:28843");
    assert_eq!(made["certSha256"], pin);
    let (key, _) = device_key(7);

    // The device signs the query string too; leaving it out is refused.
    let path = "/api/devices?view=all";
    let (status, body) =
        device_call(&server.remote, &key, &device_id, Method::GET, path, path).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = device_call(
        &server.remote,
        &key,
        &device_id,
        Method::GET,
        "/api/devices",
        path,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // A signed health check gets the whole answer.
    let (status, health) = device_call(
        &server.remote,
        &key,
        &device_id,
        Method::GET,
        "/healthz",
        "/healthz",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(health["version"].is_string(), "{health}");

    // The operator secret stays on the server's own computer.
    let response = remote_client()
        .get(format!("{}/api/config", server.remote))
        .header(
            "authorization",
            authorization(&server.secret, "GET", "/api/config", b""),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["code"], "operator_secret_local_only", "{body}");
    let local = Signed::new(server.local.base.clone(), &server.secret);
    let (status, _) = local.call(Method::GET, "/api/config", None).await;
    assert_eq!(status, StatusCode::OK);

    // So does pairing without a code.
    let response = remote_client()
        .post(format!("{}/api/pair/start", server.remote))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["code"], "pairing_needs_code", "{body}");

    // Registering is in the security log.
    let events = security_log::list(&server.state.pool(), None, None, 100)
        .await
        .unwrap();
    assert!(
        events
            .iter()
            .any(|event| event.kind == "device_registered" && event.subject == device_id),
        "{events:?}"
    );
}

#[tokio::test]
async fn an_address_that_keeps_failing_is_shut_out_of_the_remote_port_only() {
    let home = tempfile::tempdir().unwrap();
    let server = serve_with_remote_port(home.path()).await;
    let (device_id, _) = register_over_remote(&server, 9).await;
    let (key, _) = device_key(9);
    let (other, _) = device_key(10);

    for attempt in 0..20 {
        // Signed with a key the device does not hold.
        let (status, _) = device_call(
            &server.remote,
            &other,
            &device_id,
            Method::GET,
            "/api/config",
            "/api/config",
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "attempt {attempt}");
    }
    // Now even the right key from that address waits.
    let (status, body) = device_call(
        &server.remote,
        &key,
        &device_id,
        Method::GET,
        "/api/config",
        "/api/config",
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
    assert_eq!(body["code"], "address_blocked");

    // The server's own computer is not shut out, and sees who is.
    let local = Signed::new(server.local.base.clone(), &server.secret);
    let (status, _) = local.call(Method::GET, "/api/config", None).await;
    assert_eq!(status, StatusCode::OK);
    let listed = local.get("/api/devices").await;
    assert_eq!(
        listed["blockedAddresses"][0]["address"], "127.0.0.1",
        "{listed}"
    );

    // The block is in the security log.
    let mut logged = false;
    for _ in 0..50 {
        let events = security_log::list(&server.state.pool(), None, None, 100)
            .await
            .unwrap();
        if events
            .iter()
            .any(|event| event.kind == "remote_address_blocked" && event.subject == "127.0.0.1")
        {
            logged = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(logged, "remote_address_blocked was not logged");
}

#[tokio::test]
async fn an_unsigned_body_from_another_computer_stays_small() {
    let home = tempfile::tempdir().unwrap();
    let server = serve_with_remote_port(home.path()).await;

    let response = remote_client()
        .post(format!("{}/api/devices/register", server.remote))
        .header("content-type", "application/json")
        .body(vec![b' '; 17 * 1024])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);

    // A device the server does not know is refused before its body is read.
    let (key, _) = device_key(11);
    let auth = device_auth::device_authorization(
        &key,
        "dev_0123456789abcdef0123",
        "POST",
        "/api/conversations",
        b"",
        rushdino_common::time::unix_secs(),
        &uuid::Uuid::new_v4().simple().to_string(),
    );
    let response = remote_client()
        .post(format!("{}/api/conversations", server.remote))
        .header("authorization", auth)
        .body(vec![b' '; 4 * 1024 * 1024])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["code"], "device_unknown");
}
