use std::time::Duration;

use reqwest::Method;
use rushdino_common::{
    config::{lock_config, PermissionPolicy},
    AppConfig, CredentialsConfig,
};
use serde_json::json;

use crate::support;

#[tokio::test]
async fn config_patch_waits_for_another_process_and_preserves_its_changes() {
    let home = tempfile::tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    let config_path = home.path().join("config.toml");
    let port = support::free_port();
    let mut config = AppConfig::load_from_path(&config_path).unwrap();
    config.port = port;
    config.data_dir = home.path().into();
    config.db_path = home.path().join("data.db");
    config.security.permission_policy = PermissionPolicy::FullAccess;
    config.save_to_path(&config_path).unwrap();
    let secret = "config-concurrency-test-secret";
    CredentialsConfig {
        api_secret: Some(secret.into()),
        ..Default::default()
    }
    .save_to_path(&home.path().join("credentials.toml"))
    .unwrap();
    let server = support::server::start_server(home.path(), port, secret).await;

    let lock = lock_config(&config_path).unwrap();
    let api = server.api.clone();
    let mut patch = tokio::spawn(async move {
        api.call(
            Method::PATCH,
            "/api/config",
            Some(json!({"log_level": "debug"})),
        )
        .await
    });
    assert!(
        tokio::time::timeout(Duration::from_millis(250), &mut patch)
            .await
            .is_err(),
        "config patch ignored the file lock"
    );
    config.security.permission_policy = PermissionPolicy::Standard;
    config.save_to_path(&config_path).unwrap();
    drop(lock);

    let (status, response) = tokio::time::timeout(Duration::from_secs(10), patch)
        .await
        .unwrap()
        .unwrap();
    assert!(status.is_success(), "{status}: {response}");
    let saved = AppConfig::load_from_path(&config_path).unwrap();
    assert_eq!(saved.security.permission_policy, PermissionPolicy::Standard);
    assert_eq!(saved.log_level, "debug");
    server.kill().await;
}

#[tokio::test]
async fn telegram_mtproto_credentials_are_validated_and_masked_before_selecting_transport() {
    let home = tempfile::tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    let config_path = home.path().join("config.toml");
    let port = support::free_port();
    let mut config = AppConfig::load_from_path(&config_path).unwrap();
    config.port = port;
    config.data_dir = home.path().into();
    config.db_path = home.path().join("data.db");
    config.save_to_path(&config_path).unwrap();
    let secret = "mtproto-config-test-secret";
    CredentialsConfig {
        api_secret: Some(secret.into()),
        ..Default::default()
    }
    .save_to_path(&home.path().join("credentials.toml"))
    .unwrap();
    let server = support::server::start_server(home.path(), port, secret).await;
    let api = &server.api;
    assert_eq!(
        api.get("/api/config").await["telegram"]["delivery_transport"],
        "bot_api"
    );
    let (status, _) = api
        .call(
            Method::PATCH,
            "/api/config",
            Some(json!({"telegram":{"delivery_transport":"mtproto"}})),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::BAD_REQUEST);
    for body in [
        json!({"telegram_api_id":123}),
        json!({"telegram_api_id":0,"telegram_api_hash":"0123456789abcdef0123456789abcdef"}),
        json!({"telegram_api_id":123,"telegram_api_hash":"not-a-hash"}),
    ] {
        let (status, _) = api
            .call(Method::PATCH, "/api/credentials", Some(body))
            .await;
        assert_eq!(status, reqwest::StatusCode::BAD_REQUEST);
    }
    let hash = "0123456789abcdef0123456789abcdef";
    let (status, probe) = api
        .call(Method::POST, "/api/telegram/mtproto/test", None)
        .await;
    assert!(status.is_success(), "{status}: {probe}");
    assert_eq!(probe["connected"], false);
    assert_eq!(
        probe["error"],
        "Enable Telegram and save the settings before testing MTProto."
    );

    let (status, credentials) = api
        .call(
            Method::PATCH,
            "/api/credentials",
            Some(json!({"telegram_api_id":123,"telegram_api_hash":hash})),
        )
        .await;
    assert!(status.is_success(), "{status}: {credentials}");
    assert_eq!(credentials["telegram_api_id"], 123);
    assert_eq!(credentials["telegram_api_hash"], "***");
    assert!(!api.get("/api/credentials").await.to_string().contains(hash));
    let (status, _) = api
        .call(
            Method::PATCH,
            "/api/config",
            Some(json!({"telegram":{"delivery_transport":"mtproto"}})),
        )
        .await;
    assert!(status.is_success());
    let mut stored =
        CredentialsConfig::load_from_path(&home.path().join("credentials.toml")).unwrap();
    stored.telegram_mtproto_session = Some("private-session".into());
    stored
        .save_to_path(&home.path().join("credentials.toml"))
        .unwrap();
    let read = api.get("/api/credentials").await;
    assert_eq!(read["telegram_mtproto_session"], "***");
    assert!(!read.to_string().contains("private-session"));
    let (status, _) = api
        .call(
            Method::PATCH,
            "/api/credentials",
            Some(json!({"telegram_mtproto_session":"***","telegram_api_hash":"***"})),
        )
        .await;
    assert!(status.is_success());
    let unchanged =
        CredentialsConfig::load_from_path(&home.path().join("credentials.toml")).unwrap();
    assert_eq!(
        unchanged.telegram_mtproto_session.as_deref(),
        Some("private-session")
    );
    let (status, _) = api
        .call(
            Method::PATCH,
            "/api/credentials",
            Some(json!({"telegram_mtproto_session":"forged"})),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::BAD_REQUEST);
    let (status, _) = api
        .call(
            Method::PATCH,
            "/api/credentials",
            Some(json!({"telegram_api_id":456,"telegram_api_hash":"***"})),
        )
        .await;
    assert!(status.is_success());
    let saved = CredentialsConfig::load_from_path(&home.path().join("credentials.toml")).unwrap();
    assert_eq!(saved.telegram_api_id, Some(456));
    assert!(saved.telegram_mtproto_session.is_none());
    assert_eq!(saved.telegram_api_hash.as_deref(), Some(hash));
    let (status, _) = api
        .call(
            Method::PATCH,
            "/api/credentials",
            Some(json!({"telegram_api_hash":null})),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::BAD_REQUEST);
    support::server::write_artifact(
        "telegram_mtproto_settings.json",
        &json!({
            "scope": "isolated settings HTTP API; no live Telegram delivery",
            "disabledConnectionProbe": probe,
            "visibleApiId": saved.telegram_api_id,
            "hashMasked": read["telegram_api_hash"] == "***",
            "managedSessionMasked": read["telegram_mtproto_session"] == "***",
            "sessionClearedOnRotation": saved.telegram_mtproto_session.is_none(),
            "transport": api.get("/api/config").await["telegram"]["delivery_transport"],
        }),
    );
    server.kill().await;
}
