use std::fs;

use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use rushdino_providers::types::{ProviderConfig, ThinkingLevel};

use super::resolve_profile_override;

fn temp_credentials_path() -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "rushdino-ws-overrides-{}.toml",
        uuid::Uuid::new_v4()
    ))
}

/// An OpenAI subscription sign-in account.
fn profile(id: &str) -> ProviderProfile {
    ProviderProfile {
        id: id.to_owned(),
        name: id.to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: None,
    }
}

fn signed_in(credentials: &mut CredentialsConfig, id: &str) {
    credentials.profiles.insert(
        id.to_owned(),
        ProfileSecrets {
            access_token: Some(format!("{id}-token")),
            ..Default::default()
        },
    );
}

fn choice(profile_id: &str, model: &str) -> Option<rushdino_common::config::ChatModelChoice> {
    Some(rushdino_common::config::ChatModelChoice {
        profile_id: profile_id.to_owned(),
        model: model.to_owned(),
    })
}

async fn codex_token(config: &ProviderConfig) -> (String, &str) {
    match config {
        ProviderConfig::OpenAI {
            auth,
            model,
            base_url: None,
        } => (auth.oauth_token().await.expect("codex token"), model),
        other => panic!("expected an OpenAI sign-in account, got {other:?}"),
    }
}

#[tokio::test]
async fn resolve_profile_override_builds_run_specific_provider_and_model() {
    let credentials_path = temp_credentials_path();
    let mut config = AppConfig {
        profiles: vec![profile("primary"), profile("secondary")],
        chat_model_choice: choice("secondary", "gpt-6.2-astra"),
        ..AppConfig::default()
    };
    let mut credentials = CredentialsConfig::default();
    signed_in(&mut credentials, "secondary");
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
    assert_eq!(overrides.model.as_deref(), Some("gpt-6.2-astra"));
    assert_eq!(overrides.thinking_level, Some(ThinkingLevel::Low));
    assert!(
        overrides.provider.is_some(),
        "provider override should be built"
    );

    config.chat_model_choice = choice("secondary", "gpt-6.1-terra");
    let inherited = resolve_profile_override(&config, &credentials_path, "secondary", None, None)
        .await
        .unwrap();
    assert_eq!(inherited.model.as_deref(), Some("gpt-6.3-astra"));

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

// Failure cases: a model outside the curated OpenAI or Anthropic catalog runs.
#[tokio::test]
async fn an_unlisted_model_cannot_be_chosen_for_openai_or_anthropic() {
    let credentials_path = temp_credentials_path();
    let mut claude = profile("claude");
    claude.provider_kind = Provider::Anthropic;
    let config = AppConfig {
        profiles: vec![profile("primary"), claude],
        ..AppConfig::default()
    };
    let mut credentials = CredentialsConfig::default();
    signed_in(&mut credentials, "primary");
    signed_in(&mut credentials, "claude");
    credentials.save_to_path(&credentials_path).unwrap();
    for (profile_id, model) in [("primary", "gpt-6.1-sol"), ("claude", "claude-sonnet-5-5")] {
        let result =
            resolve_profile_override(&config, &credentials_path, profile_id, Some(model), None)
                .await;
        assert!(
            matches!(&result, Err(rushdino_common::AppError::Validation(message)) if message.contains("unavailable")),
            "{model}: {:?}",
            result.err()
        );
    }
    let _ = fs::remove_file(credentials_path);
}

#[tokio::test]
async fn default_uses_a_connected_openai_profile_and_ignores_old_choice() {
    let mut claude = profile("claude");
    claude.provider_kind = Provider::Anthropic;
    let config = AppConfig {
        profiles: vec![claude, profile("signed-out"), profile("connected")],
        chat_model_choice: choice("signed-out", "old-model"),
        ..AppConfig::default()
    };
    let credentials_path = temp_credentials_path();
    let mut credentials = CredentialsConfig::default();
    signed_in(&mut credentials, "claude");
    signed_in(&mut credentials, "connected");
    credentials.save_to_path(&credentials_path).unwrap();
    let resolved = crate::provider_runtime::resolve_default_provider(
        &config,
        &mut credentials,
        &credentials_path,
    )
    .await
    .unwrap();
    assert_eq!(resolved.profile_id, "connected");
    assert_eq!(
        codex_token(&resolved.provider_config).await,
        ("connected-token".to_owned(), "gpt-6.3-astra")
    );
    let _ = fs::remove_file(credentials_path);
}

#[tokio::test]
async fn default_without_openai_explains_how_to_connect() {
    let mut only_profile = profile("anthropic");
    only_profile.provider_kind = Provider::Anthropic;
    let mut config = AppConfig {
        profiles: vec![only_profile],
        ..AppConfig::default()
    };
    config.local_clis.discover_system_paths = false;
    let error = crate::provider_runtime::resolve_default_provider(
        &config,
        &mut CredentialsConfig::default(),
        &temp_credentials_path(),
    )
    .await
    .unwrap_err();
    assert!(error
        .to_string()
        .contains("Connect your ChatGPT or Claude subscription"));
}

#[cfg(unix)]
#[tokio::test]
async fn hosted_defaults_do_not_probe_implicit_cli_providers() {
    use crate::provider_runtime::{resolve_available_subscription, ProviderResolveDeps};
    use rushdino_common::config::RemoteMode;
    use std::os::unix::fs::PermissionsExt;

    let home = tempfile::tempdir().unwrap();
    let bin = home.path().join("opencode");
    fs::write(&bin, "#!/bin/sh\necho called >> \"$HOME/cli-calls\"\ncase \"$1\" in models) echo 'fixture/model' ;; esac\n").unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    let codex = home.path().join("codex");
    fs::write(
        &codex,
        "#!/bin/sh\necho called >> \"$HOME/cli-calls\"\nexit 1\n",
    )
    .unwrap();
    fs::set_permissions(&codex, fs::Permissions::from_mode(0o755)).unwrap();
    let path = home.path().join("credentials.toml");
    let mut credentials = CredentialsConfig::default();
    signed_in(&mut credentials, "hosted");
    credentials.save_to_path(&path).unwrap();
    let mut config = AppConfig {
        profiles: vec![profile("hosted")],
        ..AppConfig::default()
    };
    config.local_clis.home = Some(home.path().to_owned());
    config.local_clis.bin_dirs = vec![home.path().to_owned()];
    config.local_clis.discover_system_paths = false;

    for mode in [RemoteMode::Edge, RemoteMode::Tls] {
        config.remote.mode = mode;
        let resolved =
            crate::provider_runtime::resolve_default_provider(&config, &mut credentials, &path)
                .await
                .unwrap();
        assert_eq!(resolved.profile_id, "hosted");
        // The non-mock metadata endpoint is unavailable in tests, so inherited resolution
        // must fail closed without trying a local CLI as an alternative.
        assert!(resolve_available_subscription(
            &config,
            &credentials,
            &path,
            ProviderResolveDeps::default()
        )
        .await
        .is_err());
        assert!(!home.path().join("cli-calls").exists());
    }

    config.profiles.clear();
    config.chat_model_choice = choice("cli:opencode", "fixture/model");
    assert_eq!(
        crate::provider_runtime::resolve_default_provider(&config, &mut credentials, &path)
            .await
            .unwrap()
            .profile_id,
        "cli:opencode"
    );
    assert!(home.path().join("cli-calls").exists());
    let pinned = crate::provider_runtime::resolve_available_profile(
        &config,
        &credentials,
        &path,
        ProviderResolveDeps::default(),
        "cli:opencode",
        Some("fixture/model"),
        false,
    )
    .await
    .unwrap();
    assert_eq!(pinned.profile_id, "cli:opencode");
    fs::remove_file(home.path().join("cli-calls")).unwrap();
    config.chat_model_choice = None;
    assert!(
        crate::provider_runtime::resolve_default_provider(&config, &mut credentials, &path)
            .await
            .is_err()
    );
    assert!(!home.path().join("cli-calls").exists());
    config.remote.mode = RemoteMode::Off;
    assert_eq!(
        crate::provider_runtime::resolve_default_provider(&config, &mut credentials, &path)
            .await
            .unwrap()
            .profile_id,
        "cli:opencode"
    );
}

#[tokio::test]
async fn hosted_inherited_model_uses_the_servers_advertised_oauth_models() {
    use crate::provider_runtime::{resolve_available_subscription, ProviderResolveDeps};
    use axum::{routing::get, Router};
    use rushdino_common::config::RemoteMode;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        axum::serve(listener, Router::new().route("/v1/models", get(|| async {
            r#"{"models":[{"slug":"gpt-6.2-sol","visibility":"list","is_default":true},{"slug":"gpt-6.3-astra","visibility":"list"}]}"#
        }))).await.unwrap();
    });
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("credentials.toml");
    let mut credentials = CredentialsConfig::default();
    signed_in(&mut credentials, "hosted");
    credentials.save_to_path(&path).unwrap();
    let mut account = profile("hosted");
    account.base_url = Some(base);
    let mut config = AppConfig {
        profiles: vec![account],
        ..AppConfig::default()
    };
    config.local_clis.home = Some(home.path().to_owned());
    config.local_clis.discover_system_paths = false;
    for mode in [RemoteMode::Edge, RemoteMode::Tls] {
        config.remote.mode = mode;
        for saved in [None, Some("gpt-6.2-sol")] {
            config.chat_model_choice = saved.and_then(|model| choice("hosted", model));
            let resolved = resolve_available_subscription(
                &config,
                &credentials,
                &path,
                ProviderResolveDeps::default(),
            )
            .await
            .unwrap();
            assert_eq!(resolved.profile_id, "hosted");
            assert!(
                matches!(resolved.provider_config, ProviderConfig::OpenAI { model, .. } if model == saved.unwrap_or("gpt-6.3-astra"))
            );
        }
    }
    // A previously selected CLI should not run once direct sign-in succeeds.
    config.chat_model_choice = choice("cli:codex", "gpt-6.3-astra");
    let selected = resolve_available_subscription(
        &config,
        &credentials,
        &path,
        ProviderResolveDeps::default(),
    )
    .await
    .unwrap();
    assert_eq!(selected.profile_id, "hosted");
    server.abort();
}

#[tokio::test]
async fn default_keeps_saved_account_but_replaces_its_old_model() {
    let config = AppConfig {
        profiles: vec![profile("first"), profile("saved")],
        chat_model_choice: choice("saved", "old-model"),
        ..AppConfig::default()
    };
    let credentials_path = temp_credentials_path();
    let mut credentials = CredentialsConfig::default();
    signed_in(&mut credentials, "first");
    signed_in(&mut credentials, "saved");
    credentials.save_to_path(&credentials_path).unwrap();
    let resolved = crate::provider_runtime::resolve_default_provider(
        &config,
        &mut credentials,
        &credentials_path,
    )
    .await
    .unwrap();
    assert_eq!(resolved.profile_id, "saved");
    assert_eq!(
        codex_token(&resolved.provider_config).await,
        ("saved-token".to_owned(), "gpt-6.3-astra")
    );
    let _ = fs::remove_file(credentials_path);
}

#[tokio::test]
async fn a_single_signed_in_anthropic_account_can_start_the_runtime() {
    let home = tempfile::tempdir().unwrap();
    let mut claude = profile("claude-only");
    claude.provider_kind = Provider::Anthropic;
    let mut config = AppConfig {
        profiles: vec![claude],
        ..AppConfig::default()
    };
    config.local_clis.discover_system_paths = false;
    let mut credentials = CredentialsConfig::default();
    signed_in(&mut credentials, "claude-only");
    let path = home.path().join("credentials.toml");
    credentials.save_to_path(&path).unwrap();
    let resolved =
        crate::provider_runtime::resolve_default_provider(&config, &mut credentials, &path)
            .await
            .unwrap();
    assert_eq!(resolved.profile_id, "claude-only");
    assert!(
        matches!(resolved.provider_config, ProviderConfig::Anthropic { model, .. }
        if model == rushdino_providers::catalog::DEFAULT_ANTHROPIC_MODEL)
    );
}

// Failure cases: a saved OpenAI or Anthropic API-key profile runs, its key is sent anywhere, or
// the failure does not say to sign in.
#[tokio::test]
async fn a_saved_api_key_profile_never_runs() {
    let mut api_key = profile("api-key");
    api_key.auth_method = AuthMethod::ApiKey;
    let mut claude_key = profile("claude-key");
    claude_key.provider_kind = Provider::Anthropic;
    claude_key.auth_method = AuthMethod::ApiKey;
    let config = AppConfig {
        profiles: vec![api_key, claude_key, profile("signed-in")],
        chat_model_choice: choice("api-key", "gpt-6.2-sol"),
        ..AppConfig::default()
    };
    let credentials_path = temp_credentials_path();
    let mut credentials = CredentialsConfig::default();
    signed_in(&mut credentials, "signed-in");
    for id in ["api-key", "claude-key"] {
        credentials.profiles.insert(
            id.into(),
            ProfileSecrets {
                api_key: Some(format!("{id}-key")),
                access_token: Some(format!("{id}-token")),
                ..Default::default()
            },
        );
    }
    credentials.save_to_path(&credentials_path).unwrap();

    // A saved API-key choice fails instead of switching to another account.
    let error = crate::provider_runtime::resolve_default_provider(
        &config,
        &mut credentials,
        &credentials_path,
    )
    .await
    .unwrap_err();
    assert!(
        error.to_string().contains("Sign in from Settings"),
        "{error}"
    );
    let unchosen = AppConfig {
        chat_model_choice: None,
        ..config.clone()
    };
    let resolved = crate::provider_runtime::resolve_default_provider(
        &unchosen,
        &mut credentials,
        &credentials_path,
    )
    .await
    .unwrap();
    assert_eq!(
        resolved.profile_id, "signed-in",
        "API-key profiles are skipped"
    );
    for profile_id in ["api-key", "claude-key"] {
        let error = resolve_profile_override(&config, &credentials_path, profile_id, None, None)
            .await
            .err()
            .expect("an API-key profile never resolves");
        assert!(
            error.to_string().contains("Sign in from Settings"),
            "{profile_id}: {error}"
        );
    }
    let _ = fs::remove_file(credentials_path);
}

// Failure cases: a subscription token is sent to a saved base URL on a foreign host, or an
// account saved with the official URL stops running.
#[tokio::test]
async fn a_sign_in_token_never_goes_to_a_saved_foreign_base_url() {
    let mut openai = profile("openai-url");
    openai.base_url = Some("https://example.test/v1".into());
    let mut claude = profile("claude-url");
    claude.provider_kind = Provider::Anthropic;
    claude.base_url = Some("https://claude.example.test".into());
    let mut official = profile("claude-official");
    official.provider_kind = Provider::Anthropic;
    official.base_url = Some("https://api.anthropic.com".into());
    let config = AppConfig {
        profiles: vec![openai, claude, official],
        chat_model_choice: choice("openai-url", "gpt-6.2-sol"),
        ..AppConfig::default()
    };
    let credentials_path = temp_credentials_path();
    let mut credentials = CredentialsConfig::default();
    for id in ["openai-url", "claude-url", "claude-official"] {
        signed_in(&mut credentials, id);
    }
    credentials.save_to_path(&credentials_path).unwrap();

    for (id, model) in [
        ("openai-url", Some("gpt-6.2-sol")),
        ("claude-url", Some("claude-opus-5-5")),
    ] {
        let error = crate::provider_runtime::resolve_selected_provider(
            &config,
            &mut credentials,
            &credentials_path,
            id,
            model,
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("remove the custom base URL"),
            "{id}: {error}"
        );
        assert!(
            !error.contains("-token"),
            "{id}: the token stays out of the error"
        );
    }
    let resolved = crate::provider_runtime::resolve_selected_provider(
        &config,
        &mut credentials,
        &credentials_path,
        "claude-official",
        Some("claude-opus-5-5"),
    )
    .await
    .unwrap();
    assert!(matches!(
        resolved.provider_config,
        ProviderConfig::Anthropic { base_url: None, .. }
    ));
    // A saved default choice on a foreign host cannot run the default model either.
    assert!(crate::provider_runtime::resolve_default_provider(
        &config,
        &mut credentials,
        &credentials_path,
    )
    .await
    .is_err());
    let _ = fs::remove_file(credentials_path);
}

#[tokio::test]
async fn an_unsupported_effort_is_rejected_for_a_listed_model() {
    let credentials_path = temp_credentials_path();
    let config = AppConfig {
        profiles: vec![profile("primary")],
        ..AppConfig::default()
    };
    let mut credentials = CredentialsConfig::default();
    signed_in(&mut credentials, "primary");
    credentials.save_to_path(&credentials_path).unwrap();
    let result = resolve_profile_override(
        &config,
        &credentials_path,
        "primary",
        Some("gpt-6.2-sol"),
        Some(ThinkingLevel::Minimal),
    )
    .await;
    assert!(
        matches!(result, Err(rushdino_common::AppError::Validation(message)) if message.contains("reasoning effort"))
    );
    let _ = fs::remove_file(credentials_path);
}
