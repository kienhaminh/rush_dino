use std::path::{Path, PathBuf};

use axum::http::StatusCode;
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::Value;

use crate::support::{self, signed};

const SECRET: &str = "capabilities-test-secret";

fn write_shim(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, "#!/bin/sh\nexit 0\n").expect("write shim");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .expect("chmod shim");
    }
    path
}

#[tokio::test]
async fn system_capabilities_reports_layers_clis_and_redacts_secrets() {
    let home = tempfile::tempdir().expect("tempdir");
    let shim_dir = home.path().join("shims");
    std::fs::create_dir_all(&shim_dir).expect("create shim dir");
    let codex_shim = write_shim(&shim_dir, "codex");
    let claude_shim = write_shim(&shim_dir, "claude");
    let agy_shim = write_shim(&shim_dir, "agy");

    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("init home");
    let mut config =
        AppConfig::load_from_path(&home.path().join("config.toml")).expect("load config");
    config.local_clis.bin_dirs = vec![shim_dir];
    config.local_clis.home = Some(home.path().to_path_buf());
    config.profiles = vec![
        ProviderProfile {
            id: "openai-sub".to_owned(),
            name: "OpenAI OAuth".to_owned(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::OAuth,
            base_url: None,
        },
        ProviderProfile {
            id: "claude-sub".to_owned(),
            name: "Claude OAuth".to_owned(),
            provider_kind: Provider::Anthropic,
            auth_method: AuthMethod::OAuth,
            base_url: None,
        },
        ProviderProfile {
            id: "openrouter-key".to_owned(),
            name: "OpenRouter".to_owned(),
            provider_kind: Provider::OpenRouter,
            auth_method: AuthMethod::ApiKey,
            base_url: None,
        },
    ];
    config.chat_model_choice = Some(support::chat_on("openai-sub", "gpt-5.4"));

    let secret_token = "tok-super-secret-oauth-value";
    let secret_api_key = "sk-or-super-secret-api-key";
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "openai-sub".to_owned(),
        ProfileSecrets {
            access_token: Some(secret_token.to_owned()),
            refresh_token: Some("refresh-secret-value".to_owned()),
            ..Default::default()
        },
    );
    credentials.profiles.insert(
        "openrouter-key".to_owned(),
        ProfileSecrets {
            api_key: Some(secret_api_key.to_owned()),
            ..Default::default()
        },
    );

    let (app, state) = support::build_test_app_with_state(home.path(), config, credentials).await;
    let server = signed::OwnedServer::start(app).await;

    // Unauthenticated callers are rejected.
    let unauth = reqwest::get(format!("{}/api/system/capabilities", server.base))
        .await
        .expect("unauth request");
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // Operator can inspect capabilities.
    let api = signed::Signed::new(server.base.clone(), SECRET);
    let body: Value = api.get("/api/system/capabilities").await;
    let serialized = body.to_string();
    assert!(!serialized.contains(secret_token), "{serialized}");
    assert!(!serialized.contains(secret_api_key), "{serialized}");
    assert!(!serialized.contains("refresh-secret-value"), "{serialized}");

    assert_eq!(body["layers"]["layerA"]["id"], "layer_a_llm_provider");
    assert_eq!(body["layers"]["layerB"]["id"], "layer_b_cli_tool");
    assert_eq!(body["layers"]["layerB"]["boundary"], "cli_only");

    let providers = body["providers"].as_array().expect("providers array");
    assert_eq!(providers.len(), 3);
    let provider_by_id = |id: &str| {
        providers
            .iter()
            .find(|entry| entry["id"] == id)
            .unwrap_or_else(|| panic!("missing provider {id}: {body}"))
    };

    let openai = provider_by_id("openai-sub");
    assert_eq!(openai["authMode"], "subscription_oauth");
    assert_eq!(openai["layer"], "layer_a_llm_provider");
    assert_eq!(openai["connected"], true);
    assert_eq!(openai["supportsSubscriptionQuota"], true);

    let claude = provider_by_id("claude-sub");
    assert_eq!(claude["authMode"], "subscription_oauth");
    assert_eq!(claude["connected"], false);
    assert_eq!(claude["supportsSubscriptionQuota"], true);

    let openrouter = provider_by_id("openrouter-key");
    assert_eq!(openrouter["authMode"], "api_key");
    assert_eq!(openrouter["connected"], true);
    assert_eq!(openrouter["supportsSubscriptionQuota"], false);

    let clis = body["localClis"].as_array().expect("localClis array");
    let cli_ids: Vec<&str> = clis.iter().filter_map(|c| c["id"].as_str()).collect();
    assert_eq!(cli_ids, vec!["codex", "claude", "agy", "opencode"]);
    let cli_by_id = |id: &str| {
        clis.iter()
            .find(|entry| entry["id"] == id)
            .unwrap_or_else(|| panic!("missing cli {id}: {body}"))
    };

    for (id, expected_path) in [
        ("codex", &codex_shim),
        ("claude", &claude_shim),
        ("agy", &agy_shim),
    ] {
        let entry = cli_by_id(id);
        assert_eq!(entry["available"], true, "{entry}");
        assert_eq!(
            entry["path"].as_str(),
            Some(expected_path.to_string_lossy().as_ref())
        );
        assert_eq!(entry["layer"], "layer_b_cli_tool");
        assert_eq!(entry["authMode"], "cli_only");
        assert_eq!(entry["boundary"], "cli_only");
    }

    // Teammates read capabilities in-process; HTTP rejects caller tokens.
    let engine = state.engine().expect("engine");
    let caps_tool = engine
        .tool_registry()
        .get("codex_request_guide")
        .expect("codex_request_guide tool");
    let ctx = rushdino_agent::runtime_context::ToolExecutionContext {
        actor_id: "forge".to_owned(),
        conversation_id: Some("inbox-forge@desktop".to_owned()),
        run_id: Some("run-cap-1".to_owned()),
        ..Default::default()
    };
    let caps_raw = caps_tool
        .execute_with_context(&ctx, serde_json::json!({}))
        .await
        .expect("in-process capabilities");
    let caps_json: Value = serde_json::from_str(&caps_raw).expect("capabilities json");
    assert!(caps_json["local_clis"].is_null(), "{caps_json}");
    assert!(caps_json["guidance"]
        .as_str()
        .unwrap()
        .contains("Check Codex CLI"));
    let denied_res = reqwest::Client::new()
        .get(format!("{}/api/system/capabilities", server.base))
        .header(
            "x-rushdino-caller-token",
            "rdct_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        )
        .send()
        .await
        .expect("agent request");
    assert_eq!(denied_res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn system_capabilities_works_on_fresh_home_without_providers() {
    let home = tempfile::tempdir().expect("tempdir");
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("init home");
    let config = AppConfig::load_from_path(&home.path().join("config.toml")).expect("load config");
    let credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    };

    let (app, _) = support::build_test_app_with_state(home.path(), config, credentials).await;
    let server = signed::OwnedServer::start(app).await;
    let api = signed::Signed::new(server.base.clone(), SECRET);

    let body: Value = api.get("/api/system/capabilities").await;
    assert_eq!(body["providers"], serde_json::json!([]));
    assert!(body["activeProvider"].is_null());
    assert_eq!(
        body["localClis"].as_array().map(Vec::len),
        Some(4),
        "{body}"
    );
}
