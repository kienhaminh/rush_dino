use std::{fs, path::PathBuf};

use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};

use rushdino_auth::OAuthTokens;
use rushdino_common::config::ProfileSecrets;

use super::{
    resolve_default_profile_provider, store_refreshed_tokens, validate_default_profile_execution,
    Stored,
};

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

// How storing a refreshed OAuth token pair can go wrong, written before the code:
// - two refreshes of one profile both store theirs, so the second overwrites the refresh token the
//   first rotated and the next refresh uses a dead token;
// - a profile disconnected while the refresh ran is created again with the new tokens;
// - the refreshed tokens go into a stale copy of the credentials and erase what changed on disk;
// - a concurrent refresh whose access token is missing is adopted as if it had one.
fn oauth_secrets(access: Option<&str>, refresh: &str) -> ProfileSecrets {
    ProfileSecrets {
        api_key: None,
        access_token: access.map(str::to_owned),
        refresh_token: Some(refresh.to_owned()),
        token_expires_at: Some(100),
    }
}

fn tokens(access: &str, refresh: &str) -> OAuthTokens {
    OAuthTokens {
        access_token: access.to_owned(),
        refresh_token: refresh.to_owned(),
        expires_at: 9_999,
    }
}

#[test]
fn a_refresh_that_nobody_raced_is_stored() {
    let mut credentials = CredentialsConfig::default();
    credentials
        .profiles
        .insert("primary".to_owned(), oauth_secrets(Some("old"), "r1"));
    let stored = store_refreshed_tokens(&mut credentials, "primary", "r1", &tokens("new", "r2"))
        .expect("stored");
    assert_eq!(stored, Stored::Refreshed);
    let secrets = &credentials.profiles["primary"];
    assert_eq!(secrets.access_token.as_deref(), Some("new"));
    assert_eq!(secrets.refresh_token.as_deref(), Some("r2"));
    assert_eq!(secrets.token_expires_at, Some(9_999));
}

#[test]
fn a_concurrent_refresh_wins_and_is_not_overwritten() {
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "primary".to_owned(),
        oauth_secrets(Some("rotated-access"), "rotated-refresh"),
    );
    let stored =
        store_refreshed_tokens(&mut credentials, "primary", "r1", &tokens("late", "late-r"))
            .expect("adopted");
    assert_eq!(stored, Stored::Adopted("rotated-access".to_owned()));
    let secrets = &credentials.profiles["primary"];
    assert_eq!(secrets.access_token.as_deref(), Some("rotated-access"));
    assert_eq!(secrets.refresh_token.as_deref(), Some("rotated-refresh"));
}

#[test]
fn a_profile_disconnected_during_the_refresh_is_not_brought_back() {
    let mut credentials = CredentialsConfig::default();
    let result = store_refreshed_tokens(&mut credentials, "primary", "r1", &tokens("new", "r2"));
    assert!(result.is_err());
    assert!(credentials.profiles.is_empty());
}

#[test]
fn a_concurrent_refresh_without_an_access_token_is_an_error() {
    let mut credentials = CredentialsConfig::default();
    credentials
        .profiles
        .insert("primary".to_owned(), oauth_secrets(None, "rotated-refresh"));
    assert!(
        store_refreshed_tokens(&mut credentials, "primary", "r1", &tokens("late", "late-r"))
            .is_err()
    );
}
