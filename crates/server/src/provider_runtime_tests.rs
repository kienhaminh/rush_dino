use std::{fs, path::PathBuf};

use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};

use super::{resolve_default_profile_provider, validate_default_profile_execution};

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

#[test]
fn rejects_missing_default_profile_when_no_credentials() {
    let config = AppConfig {
        active_provider: Provider::OpenAI,
        ollama: rushdino_common::config::OllamaConfig {
            base_url: "".to_owned(),
            model: "".to_owned(),
        },
        ..AppConfig::default()
    };
    let credentials = CredentialsConfig::default();

    let err = validate_default_profile_execution(&config, &credentials)
        .expect_err("missing credentials and default profile must fail");
    assert!(err.to_string().contains("default_profile_id is not set"));
}

#[tokio::test]
async fn auto_selects_anthropic_when_only_anthropic_present() {
    let config = AppConfig::default();

    let mut credentials = CredentialsConfig {
        anthropic_api_key: Some("sk-ant-direct".to_owned()),
        ..CredentialsConfig::default()
    };
    let temp_path = temp_credentials_path();

    let resolved = resolve_default_profile_provider(&config, &mut credentials, temp_path.as_path())
        .await
        .expect("should auto-select anthropic");

    assert_eq!(resolved.profile_id, "anthropic");
    assert_eq!(resolved.provider_kind, Provider::Anthropic);

    let _ = fs::remove_file(temp_path);
}

#[tokio::test]
async fn rejects_oauth_profile_with_no_stored_credentials() {
    let config = AppConfig {
        default_profile_id: Some("primary".to_owned()),
        profiles: vec![openai_oauth_profile()],
        ..AppConfig::default()
    };

    let mut credentials = CredentialsConfig::default();
    let temp_path = temp_credentials_path();

    let err = resolve_default_profile_provider(&config, &mut credentials, temp_path.as_path())
        .await
        .expect_err("oauth profile with no credentials must fail");
    assert!(err.to_string().contains("please log in again"));

    let _ = fs::remove_file(temp_path);
}
