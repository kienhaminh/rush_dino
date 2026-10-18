use std::time::Duration;

use rushdino_common::config::{
    AuthMethod, CredentialsConfig, ProfileSecrets, Provider, ProviderProfile,
};

use super::*;

const PROFILE: &str = "codex";
const NOW: i64 = 1_800_000_000;
const TRIAL: Duration = Duration::from_secs(900);

fn profile() -> ProviderProfile {
    ProviderProfile {
        id: PROFILE.to_owned(),
        name: "OpenAI Codex".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        default_model: "gpt-6-luna".to_owned(),
        base_url: None,
    }
}

fn signed_in(access: &str, expires_at: Option<i64>) -> ProfileSecrets {
    ProfileSecrets {
        access_token: Some(access.to_owned()),
        refresh_token: Some("refresh-source".to_owned()),
        token_expires_at: expires_at,
        ..ProfileSecrets::default()
    }
}

fn save(path: &Path, api_secret: &str, secrets: ProfileSecrets) {
    let mut credentials = CredentialsConfig {
        api_secret: Some(api_secret.to_owned()),
        ..CredentialsConfig::default()
    };
    credentials.profiles.insert(PROFILE.to_owned(), secrets);
    credentials.save_to_path(path).unwrap();
}

fn load(path: &Path) -> ProfileSecrets {
    CredentialsConfig::load_from_path(path).unwrap().profiles[PROFILE].clone()
}

#[test]
fn an_api_key_profile_keeps_only_its_key() {
    let source = ProfileSecrets {
        api_key: Some("sk-source".to_owned()),
        access_token: Some("stray".to_owned()),
        refresh_token: Some("stray-refresh".to_owned()),
        token_expires_at: Some(NOW),
    };
    let shard = shard_secrets(Some(&source), &AuthMethod::ApiKey);
    assert_eq!(shard.api_key.as_deref(), Some("sk-source"));
    assert_eq!(shard.access_token, None);
    assert_eq!(shard.refresh_token, None);
}

#[test]
fn an_oauth_profile_keeps_the_access_token_but_never_the_refresh_token() {
    let source = signed_in("access-1", Some(NOW + 3600));
    let shard = shard_secrets(Some(&source), &AuthMethod::OAuth);
    assert_eq!(shard.access_token.as_deref(), Some("access-1"));
    assert_eq!(shard.token_expires_at, Some(NOW + 3600));
    assert_eq!(shard.refresh_token, None);
    assert_eq!(shard.api_key, None);
}

/// The server refreshes only with a refresh token, so a shard with an expired
/// token fails to sign in instead of rotating the source's tokens.
#[tokio::test]
async fn a_shard_with_an_expired_token_does_not_refresh() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("credentials.toml");
    let expired = shard_secrets(Some(&signed_in("access-1", Some(1))), &AuthMethod::OAuth);
    save(&path, "shard-secret", expired.clone());
    let mut credentials = CredentialsConfig::load_from_path(&path).unwrap();

    let result = rushdino_auth::valid_access_token(&profile(), &mut credentials, &path).await;

    assert!(result.is_err());
    assert_eq!(load(&path), expired);
}

#[test]
fn the_source_token_comes_without_its_refresh_token() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.toml");
    save(
        &source,
        "source-secret",
        signed_in("access-2", Some(NOW + 3600)),
    );

    let secrets = fresh_access_token(&source, PROFILE, TRIAL, NOW).unwrap();

    assert_eq!(secrets.access_token.as_deref(), Some("access-2"));
    assert_eq!(secrets.token_expires_at, Some(NOW + 3600));
    assert_eq!(secrets.refresh_token, None);
    assert_eq!(load(&source), signed_in("access-2", Some(NOW + 3600)));
}

#[test]
fn a_token_that_expires_within_a_trial_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.toml");
    save(
        &source,
        "source-secret",
        signed_in("access-2", Some(NOW + 300)),
    );

    let error = fresh_access_token(&source, PROFILE, TRIAL, NOW).unwrap_err();

    assert!(error.contains("source home's server"), "{error}");
    assert!(!error.contains("access-2"), "{error}");
}

#[test]
fn a_token_without_an_expiry_is_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.toml");
    save(&source, "source-secret", signed_in("access-2", None));

    let secrets = fresh_access_token(&source, PROFILE, TRIAL, NOW).unwrap();
    assert_eq!(secrets.access_token.as_deref(), Some("access-2"));
}

#[test]
fn a_signed_out_source_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.toml");
    save(&source, "source-secret", ProfileSecrets::default());

    let error = fresh_access_token(&source, PROFILE, TRIAL, NOW).unwrap_err();
    assert!(error.contains("sign in"), "{error}");
}

/// Against a real shard server: each new token reaches it through the API,
/// the refresh token never does, and a token about to expire stops the trial.
#[tokio::test]
async fn a_shard_takes_each_new_token_from_the_source_and_never_its_refresh_token() {
    let source = tempfile::tempdir().unwrap();
    rushdino_common::init::ensure_rushdino_dir_at(source.path()).unwrap();
    let config_path = source.path().join("config.toml");
    let mut config = rushdino_common::AppConfig::load_from_path(&config_path).unwrap();
    config.profiles = vec![profile()];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: PROFILE.to_owned(),
        model: None,
    });
    config.save_to_path(&config_path).unwrap();
    let credentials = source.path().join("credentials.toml");
    let now = rushdino_common::time::unix_secs() as i64;
    save(
        &credentials,
        "source-secret",
        signed_in("access-1", Some(now + 7200)),
    );

    let (eval, _) = crate::harness::Eval::start(source.path()).await;
    let shard = eval.home.join("credentials.toml");
    assert_eq!(load(&shard).refresh_token, None);
    eval.sync_oauth(TRIAL).await.unwrap();

    save(
        &credentials,
        "source-secret",
        signed_in("access-2", Some(now + 7200)),
    );
    eval.sync_oauth(TRIAL).await.unwrap();
    let synced = load(&shard);
    assert_eq!(synced.access_token.as_deref(), Some("access-2"));
    assert_eq!(synced.refresh_token, None);
    assert!(eval.secrets().contains(&"access-2".to_owned()));

    save(
        &credentials,
        "source-secret",
        signed_in("access-3", Some(now + 60)),
    );
    assert!(eval.sync_oauth(TRIAL).await.is_err());
    assert_eq!(load(&shard).access_token.as_deref(), Some("access-2"));
    assert_eq!(
        load(&credentials).refresh_token.as_deref(),
        Some("refresh-source")
    );
    eval.stop().await;
}
