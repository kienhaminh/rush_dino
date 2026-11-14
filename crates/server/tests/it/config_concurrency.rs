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
