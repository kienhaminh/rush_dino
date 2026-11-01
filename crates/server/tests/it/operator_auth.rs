//! Operator authentication has no off switch (ADR 0063): a fresh or upgraded home gets an API
//! secret on first start, every unsigned request, the chat WebSocket included, is refused, and
//! the secret the server wrote is the one that signs. Writes
//! `$CARGO_TARGET_TMPDIR/operator_auth.json`.
//!
//! Failure modes this guards (negative cases first):
//! - an unsigned request, or a WebSocket upgrade, reaches the API on a fresh home;
//! - an upgraded config that still says `hmac_auth_enabled = false` turns authentication off;
//! - the server starts without a secret, keeps it only in memory, or replaces one the home has;
//! - the API's credential patch overwrites the operator's secret.
use std::{path::Path, sync::Arc};

use reqwest::{Method, StatusCode};
use rushdino_common::{db, AppConfig, CredentialsConfig};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Error};

use crate::support::{self, signed::Signed};

/// The production app on `home` with exactly the files there, no test signing.
async fn serve_home(home: &Path) -> (support::signed::OwnedServer, rushdino_server::AppState) {
    let config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
    let credentials =
        CredentialsConfig::load_from_path(&home.join("credentials.toml")).expect("credentials");
    let pool = Arc::new(
        db::open_and_migrate(&home.join("data.db"))
            .await
            .expect("database"),
    );
    let mut config = config;
    config.data_dir = home.to_path_buf();
    let (app, state) = rushdino_server::build_app_with_state(
        Arc::new(config),
        Arc::new(credentials),
        home.join("config.toml"),
        home.join("credentials.toml"),
        pool,
    )
    .await
    .expect("build app");
    (support::signed::OwnedServer::start(app).await, state)
}

fn file_secret(home: &Path) -> Option<String> {
    CredentialsConfig::load_from_path(&home.join("credentials.toml"))
        .expect("credentials")
        .api_secret()
        .map(str::to_owned)
}

#[tokio::test]
async fn a_fresh_or_upgraded_home_is_authenticated_from_its_first_start() {
    let mut evidence: Vec<Value> = Vec::new();
    for (case, legacy_config) in [
        ("fresh home", ""),
        (
            "upgraded home with HMAC off",
            "\n[security]\nhmac_auth_enabled = false\n",
        ),
    ] {
        let home = tempfile::tempdir().unwrap();
        rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("home");
        let config_path = home.path().join("config.toml");
        let config = std::fs::read_to_string(&config_path).unwrap();
        std::fs::write(&config_path, format!("{config}{legacy_config}")).unwrap();
        assert_eq!(file_secret(home.path()), None, "{case}: no secret yet");

        let (server, _state) = serve_home(home.path()).await;
        let client = reqwest::Client::new();
        let unsigned = client
            .get(format!("{}/api/config", server.base))
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(unsigned, StatusCode::UNAUTHORIZED, "{case}: unsigned read");
        let unsigned_write = client
            .post(format!("{}/api/system/kill-switch", server.base))
            .json(&json!({"engaged": true}))
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(
            unsigned_write,
            StatusCode::UNAUTHORIZED,
            "{case}: unsigned write"
        );
        let url = server.base.replacen("http://", "ws://", 1) + "/api/ws/chat";
        let socket = tokio_tungstenite::connect_async(url.into_client_request().unwrap()).await;
        let socket_status = match socket {
            Err(Error::Http(response)) => response.status().as_u16(),
            Err(other) => panic!("{case}: {other:?}"),
            Ok(_) => 101,
        };
        assert_eq!(socket_status, 401, "{case}: unsigned WebSocket upgrade");

        let secret = file_secret(home.path()).expect("the first start wrote a secret");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(home.path().join("credentials.toml"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600, "{case}: credentials stay owner-only");
        }
        let api = Signed::new(server.base.clone(), &secret);
        let (status, _) = api.call(Method::GET, "/api/config", None).await;
        assert_eq!(status, StatusCode::OK, "{case}: the written secret signs");
        let socket = support::signed::connect_chat(&server.base, &secret).await;
        drop(socket);

        // The credential patch cannot replace the operator's secret.
        api.send(
            Method::PATCH,
            "/api/credentials",
            json!({"api_secret": "chosen-by-a-caller", "brave_api_key": "b"}),
        )
        .await;
        assert_eq!(
            file_secret(home.path()).as_deref(),
            Some(secret.as_str()),
            "{case}"
        );
        evidence.push(json!({
            "case": case,
            "unsigned": unsigned.as_u16(),
            "unsignedWrite": unsigned_write.as_u16(),
            "unsignedWebSocket": socket_status,
            "signedWithWrittenSecret": 200,
        }));
        drop(server);

        // A restart keeps the same secret.
        let (again, _) = serve_home(home.path()).await;
        assert_eq!(file_secret(home.path()).as_deref(), Some(secret.as_str()));
        let (status, _) = Signed::new(again.base.clone(), &secret)
            .call(Method::GET, "/api/config", None)
            .await;
        assert_eq!(status, StatusCode::OK, "{case}: after a restart");
    }
    support::server::write_artifact("operator_auth.json", &json!(evidence));
}

#[tokio::test]
async fn a_secret_the_home_already_has_is_kept() {
    let home = tempfile::tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("home");
    CredentialsConfig {
        api_secret: Some("kept-operator-secret".to_owned()),
        ..Default::default()
    }
    .save_to_path(&home.path().join("credentials.toml"))
    .unwrap();

    let (server, _) = serve_home(home.path()).await;

    assert_eq!(
        file_secret(home.path()).as_deref(),
        Some("kept-operator-secret")
    );
    let (status, _) = Signed::new(server.base.clone(), "kept-operator-secret")
        .call(Method::GET, "/api/config", None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = Signed::new(server.base.clone(), "another-secret")
        .call(Method::GET, "/api/config", None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}
