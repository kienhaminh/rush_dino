use std::{fs, path::PathBuf};

use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};

use super::{resolve_chat_provider, resolve_profile_provider};

fn temp_credentials_path() -> PathBuf {
    std::env::temp_dir().join(format!(
        "rushdino-profile-runtime-{}.toml",
        uuid::Uuid::new_v4()
    ))
}

fn openai_profile() -> ProviderProfile {
    ProviderProfile {
        id: "primary".to_owned(),
        name: "Primary".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        default_model: "gpt-4.1-mini".to_owned(),
        base_url: Some("https://api.openai.com/v1".to_owned()),
    }
}

fn openai_oauth_profile() -> ProviderProfile {
    ProviderProfile {
        auth_method: AuthMethod::OAuth,
        default_model: "gpt-5.3-codex".to_owned(),
        ..openai_profile()
    }
}

#[tokio::test]
async fn auto_selects_anthropic_when_only_anthropic_present() {
    let config = AppConfig::default();

    let mut credentials = CredentialsConfig {
        anthropic_api_key: Some("sk-ant-direct".to_owned()),
        ..CredentialsConfig::default()
    };
    let temp_path = temp_credentials_path();

    let resolved = resolve_chat_provider(&config, &mut credentials, temp_path.as_path())
        .await
        .expect("should auto-select anthropic");

    assert_eq!(resolved.profile_id, "anthropic");
    assert_eq!(resolved.provider_kind, Provider::Anthropic);

    let _ = fs::remove_file(temp_path);
}

#[tokio::test]
async fn rejects_oauth_profile_with_no_stored_credentials() {
    let config = AppConfig {
        background_model: Some(rushdino_common::config::BackgroundModel::new(
            "primary".to_owned(),
            "gpt-5.3-codex".to_owned(),
        )),
        profiles: vec![openai_oauth_profile()],
        ..AppConfig::default()
    };

    let mut credentials = CredentialsConfig::default();
    let temp_path = temp_credentials_path();

    let err = resolve_profile_provider(&config, &mut credentials, temp_path.as_path(), "primary")
        .await
        .expect_err("oauth profile with no credentials must fail");
    assert!(err.to_string().contains("Sign in again"));

    let _ = fs::remove_file(temp_path);
}
