use std::time::Duration;

use reqwest::Method;
use rushdino_common::{config::lock_config, AppConfig, CredentialsConfig};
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
    config.agent.max_iterations = Some(25);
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
    config.agent.max_iterations = Some(30);
    config.save_to_path(&config_path).unwrap();
    drop(lock);

    let (status, response) = tokio::time::timeout(Duration::from_secs(10), patch)
        .await
        .unwrap()
        .unwrap();
    assert!(status.is_success(), "{status}: {response}");
    let saved = AppConfig::load_from_path(&config_path).unwrap();
    assert_eq!(saved.agent.max_iterations, Some(30));
    assert_eq!(saved.log_level, "debug");
    server.kill().await;
}

#[tokio::test]
async fn thinking_level_dual_path_and_reload_spaces_stay_in_sync() {
    use rushdino_common::config::{
        AuthMethod, ChatModelChoice, ProfileSecrets, Provider, ProviderProfile,
    };
    use rushdino_providers::types::ThinkingLevel;

    let home = tempfile::tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).unwrap();
    let secret = "thinking-sync-secret";
    let mut config = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    config.profiles = vec![ProviderProfile {
        id: "mock".to_owned(),
        name: "mock".to_owned(),
        provider_kind: Provider::OpenRouter,
        auth_method: AuthMethod::ApiKey,
        base_url: Some("https://openrouter.ai/api/v1".to_owned()),
    }];
    config.chat_model_choice = Some(ChatModelChoice {
        profile_id: "mock".to_owned(),
        model: "anthropic/claude-sonnet-4".to_owned(),
    });
    let mut credentials = CredentialsConfig {
        api_secret: Some(secret.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "mock".to_owned(),
        ProfileSecrets {
            api_key: Some("test-key".to_owned()),
            ..Default::default()
        },
    );

    let (app, state) = support::build_configured_test_app(home.path(), config, credentials).await;
    let api = support::signed::Signed::new(support::signed::serve(app).await, secret);

    // 1. Set thinking_level via /api/system/thinking-level -> updates config, runtime override, and disk.
    let (status, body) = api
        .call(
            Method::PATCH,
            "/api/system/thinking-level",
            Some(json!({ "level": "high" })),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::OK, "{body}");
    assert_eq!(
        *state.runtime.thinking_level_override.read().unwrap(),
        Some(ThinkingLevel::High)
    );
    assert_eq!(
        AppConfig::load_from_path(&home.path().join("config.toml"))
            .unwrap()
            .agent
            .thinking_level
            .as_deref(),
        Some("high")
    );

    // 2. Patch thinking_level via PATCH /api/config -> syncs runtime override AND stays intact after refresh_engine_provider.
    let (status, body) = api
        .call(
            Method::PATCH,
            "/api/config",
            Some(json!({ "agent": { "thinking_level": "low" } })),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::OK, "{body}");
    assert_eq!(
        *state.runtime.thinking_level_override.read().unwrap(),
        Some(ThinkingLevel::Low)
    );
    rushdino_server::refresh_engine_provider(&state)
        .await
        .unwrap();
    assert_eq!(
        *state.runtime.thinking_level_override.read().unwrap(),
        Some(ThinkingLevel::Low),
        "engine refresh must not revert config.agent.thinking_level to an earlier override"
    );

    // 3. Clearing thinking_level via PATCH /api/config clears the live override too.
    let (status, body) = api
        .call(
            Method::PATCH,
            "/api/config",
            Some(json!({ "agent": { "thinking_level": null } })),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::OK, "{body}");
    assert_eq!(*state.runtime.thinking_level_override.read().unwrap(), None);

    // 4. Patching both a reload field (log_level) and spaces.enabled updates live config cleanly.
    let (status, body) = api
        .call(
            Method::PATCH,
            "/api/config",
            Some(json!({
                "log_level": "debug",
                "spaces": { "enabled": ["nonexistent-space"] }
            })),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::OK, "{body}");
    let live = state.config();
    assert_eq!(live.log_level, "debug");
    assert_eq!(live.spaces.enabled, vec!["nonexistent-space".to_owned()]);
}
