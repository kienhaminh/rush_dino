use std::fs;

use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use rushdino_providers::types::ThinkingLevel;

use super::resolve_profile_override;

fn temp_credentials_path() -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "rushdino-ws-overrides-{}.toml",
        uuid::Uuid::new_v4()
    ))
}

fn profile(id: &str) -> ProviderProfile {
    ProviderProfile {
        id: id.to_owned(),
        name: id.to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some("https://api.openai.com/v1".to_owned()),
    }
}

#[tokio::test]
async fn resolve_profile_override_builds_run_specific_provider_and_model() {
    let credentials_path = temp_credentials_path();
    let mut config = AppConfig {
        profiles: vec![profile("primary"), profile("secondary")],
        chat_model_choice: Some(rushdino_common::config::ChatModelChoice {
            profile_id: "secondary".to_owned(),
            model: "gpt-6.1-sol".to_owned(),
        }),
        ..AppConfig::default()
    };
    config.agent.model_routing.enabled = true;

    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "secondary".to_owned(),
        ProfileSecrets {
            api_key: Some("sk-secondary".to_owned()),
            ..ProfileSecrets::default()
        },
    );
    credentials
        .save_to_path(&credentials_path)
        .expect("credentials should save");

    let overrides = resolve_profile_override(
        &config,
        credentials_path.as_path(),
        "secondary",
        None,
        Some(ThinkingLevel::Low),
    )
    .await
    .expect("profile override should resolve");

    assert_eq!(overrides.profile_id.as_deref(), Some("secondary"));
    assert_eq!(overrides.provider_name.as_deref(), Some("openai"));
    assert_eq!(overrides.model.as_deref(), Some("gpt-6.1-sol"));
    assert_eq!(overrides.thinking_level, Some(ThinkingLevel::Low));
    assert!(
        overrides.model_routing.is_none(),
        "explicit model/profile bypasses routing"
    );
    assert!(
        overrides.provider.is_some(),
        "provider override should be built"
    );

    let _ = fs::remove_file(credentials_path);
}

#[tokio::test]
async fn resolve_profile_override_rejects_unknown_profile() {
    let credentials_path = temp_credentials_path();
    CredentialsConfig::default()
        .save_to_path(&credentials_path)
        .expect("credentials should save");

    let err = resolve_profile_override(
        &AppConfig::default(),
        credentials_path.as_path(),
        "missing",
        None,
        Some(ThinkingLevel::Medium),
    )
    .await
    .err()
    .expect("missing profile should fail");

    assert!(err.to_string().contains("does not exist"));

    let _ = fs::remove_file(credentials_path);
}

#[tokio::test]
async fn non_reasoning_model_rejects_explicit_effort() {
    let credentials_path = temp_credentials_path();
    let config = AppConfig {
        profiles: vec![profile("primary")],
        ..AppConfig::default()
    };
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "primary".into(),
        ProfileSecrets {
            api_key: Some("test-key".into()),
            ..ProfileSecrets::default()
        },
    );
    credentials.save_to_path(&credentials_path).unwrap();
    let result = resolve_profile_override(
        &config,
        &credentials_path,
        "primary",
        Some("gpt-4.1"),
        Some(ThinkingLevel::High),
    )
    .await;
    assert!(
        matches!(result, Err(rushdino_common::AppError::Validation(message)) if message.contains("reasoning effort"))
    );
    let _ = fs::remove_file(credentials_path);
}

#[tokio::test]
async fn default_uses_a_connected_openai_profile_and_ignores_old_choice() {
    let mut bad = profile("bad");
    bad.provider_kind = Provider::Anthropic;
    let mut custom = profile("custom");
    custom.base_url = Some("https://example.test/v1".into());
    let mut missing_key = profile("missing-key");
    missing_key.base_url = None;
    let mut connected = profile("connected");
    connected.base_url = None;
    let config = AppConfig {
        profiles: vec![bad, custom, missing_key, connected],
        chat_model_choice: Some(rushdino_common::config::ChatModelChoice {
            profile_id: "missing-key".into(),
            model: "old-model".into(),
        }),
        ..AppConfig::default()
    };
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "custom".into(),
        ProfileSecrets {
            api_key: Some("custom-key".into()),
            ..Default::default()
        },
    );
    credentials.profiles.insert(
        "connected".into(),
        ProfileSecrets {
            api_key: Some("fixture-key".into()),
            ..Default::default()
        },
    );
    let resolved = crate::provider_runtime::resolve_default_provider(
        &config,
        &mut credentials,
        &temp_credentials_path(),
    )
    .await
    .unwrap();
    assert_eq!(resolved.profile_id, "connected");
    match &resolved.provider_config {
        rushdino_providers::types::ProviderConfig::OpenAI {
            auth: rushdino_providers::types::OpenAIAuth::ApiKey { api_key },
            base_url,
            ..
        } => {
            assert_eq!(api_key, "fixture-key");
            assert!(base_url.is_none());
        }
        _ => panic!("expected official OpenAI API key profile"),
    }
    let provider =
        rushdino_providers::ProviderService::from_config(&resolved.provider_config).unwrap();
    assert_eq!(provider.model(), "gpt-6.1-terra");
}

#[tokio::test]
async fn default_without_openai_explains_how_to_connect() {
    let mut only_profile = profile("anthropic");
    only_profile.provider_kind = Provider::Anthropic;
    let config = AppConfig {
        profiles: vec![only_profile],
        ..AppConfig::default()
    };
    let error = crate::provider_runtime::resolve_default_provider(
        &config,
        &mut CredentialsConfig::default(),
        &temp_credentials_path(),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("Connect an OpenAI provider"));
}

#[tokio::test]
async fn default_keeps_saved_official_account_but_replaces_its_old_model() {
    let mut first = profile("first");
    first.base_url = None;
    let mut saved = profile("saved");
    saved.base_url = None;
    let config = AppConfig {
        profiles: vec![first, saved],
        chat_model_choice: Some(rushdino_common::config::ChatModelChoice {
            profile_id: "saved".into(),
            model: "old-model".into(),
        }),
        ..AppConfig::default()
    };
    let mut credentials = CredentialsConfig::default();
    for id in ["first", "saved"] {
        credentials.profiles.insert(
            id.into(),
            ProfileSecrets {
                api_key: Some(format!("{id}-key")),
                ..Default::default()
            },
        );
    }
    let resolved = crate::provider_runtime::resolve_default_provider(
        &config,
        &mut credentials,
        &temp_credentials_path(),
    )
    .await
    .unwrap();
    assert_eq!(resolved.profile_id, "saved");
    match &resolved.provider_config {
        rushdino_providers::types::ProviderConfig::OpenAI {
            auth: rushdino_providers::types::OpenAIAuth::ApiKey { api_key },
            model,
            ..
        } => {
            assert_eq!(api_key, "saved-key");
            assert_eq!(model, "gpt-6.1-terra");
        }
        _ => panic!("expected the saved OpenAI API key profile"),
    }
}

#[tokio::test]
async fn default_keeps_explicitly_saved_custom_endpoint_and_does_not_fallback_on_missing_key() {
    let mut official = profile("official");
    official.base_url = None;
    let mut custom = profile("custom");
    custom.base_url = Some("https://example.test/v1".into());
    let config = AppConfig {
        profiles: vec![official, custom],
        chat_model_choice: Some(rushdino_common::config::ChatModelChoice {
            profile_id: "custom".into(),
            model: "old-model".into(),
        }),
        ..AppConfig::default()
    };
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "official".into(),
        ProfileSecrets {
            api_key: Some("official-key".into()),
            ..Default::default()
        },
    );
    let error = crate::provider_runtime::resolve_default_provider(
        &config,
        &mut credentials,
        &temp_credentials_path(),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("requires an API key"));
    credentials.profiles.insert(
        "custom".into(),
        ProfileSecrets {
            api_key: Some("custom-key".into()),
            ..Default::default()
        },
    );
    let resolved = crate::provider_runtime::resolve_default_provider(
        &config,
        &mut credentials,
        &temp_credentials_path(),
    )
    .await
    .unwrap();
    assert_eq!(resolved.profile_id, "custom");
    match resolved.provider_config {
        rushdino_providers::types::ProviderConfig::OpenAI {
            auth: rushdino_providers::types::OpenAIAuth::ApiKey { api_key },
            model,
            base_url,
        } => {
            assert_eq!(api_key, "custom-key");
            assert_eq!(model, "gpt-6.1-terra");
            assert_eq!(base_url.as_deref(), Some("https://example.test/v1"));
        }
        _ => panic!("expected the saved custom endpoint"),
    }
}

#[tokio::test]
async fn explicit_official_url_is_eligible_for_api_key_and_oauth_accounts() {
    let official = profile("official");
    let config = AppConfig {
        profiles: vec![official],
        ..AppConfig::default()
    };
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "official".into(),
        ProfileSecrets {
            api_key: Some("official-key".into()),
            ..Default::default()
        },
    );
    let resolved = crate::provider_runtime::resolve_default_provider(
        &config,
        &mut credentials,
        &temp_credentials_path(),
    )
    .await
    .unwrap();
    assert_eq!(resolved.profile_id, "official");

    let mut oauth = profile("oauth");
    oauth.auth_method = AuthMethod::OAuth;
    let config = AppConfig {
        profiles: vec![oauth],
        chat_model_choice: Some(rushdino_common::config::ChatModelChoice {
            profile_id: "oauth".into(),
            model: "old-model".into(),
        }),
        ..AppConfig::default()
    };
    credentials.profiles.insert(
        "oauth".into(),
        ProfileSecrets {
            access_token: Some("oauth-token".into()),
            ..Default::default()
        },
    );
    let resolved = crate::provider_runtime::resolve_default_provider(
        &config,
        &mut credentials,
        &temp_credentials_path(),
    )
    .await
    .unwrap();
    assert_eq!(resolved.profile_id, "oauth");
    assert!(matches!(resolved.provider_config,
        rushdino_providers::types::ProviderConfig::OpenAI {
            auth: rushdino_providers::types::OpenAIAuth::Codex { ref access_token }, ref model, ..
        } if access_token == "oauth-token" && model == "gpt-6.1-terra"));
}
