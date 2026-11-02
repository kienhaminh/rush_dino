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
    let config = AppConfig {
        profiles: vec![profile("primary"), profile("secondary")],
        chat_model_choice: Some(rushdino_common::config::ChatModelChoice {
            profile_id: "secondary".to_owned(),
            model: "gpt-6.1-sol".to_owned(),
        }),
        ..AppConfig::default()
    };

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
