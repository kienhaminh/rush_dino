use rushdino_common::{config::McpOAuthGrant, AppConfig, CredentialsConfig};

use super::*;

const CONNECTOR_TOKEN: &str = "gho_connector0123456789abcdef";
const CLI_TOKEN: &str = "gho_cli0123456789abcdef0123";

fn store(dir: &Path, grant: Option<McpOAuthGrant>) -> Arc<ConfigStore> {
    let config = dir.join("config.toml");
    let credentials_path = dir.join("credentials.toml");
    AppConfig::default().save_to_path(&config).unwrap();
    let mut credentials = CredentialsConfig::default();
    if let Some(grant) = grant {
        credentials.mcp_oauth.insert("github".into(), grant);
    }
    credentials.save_to_path(&credentials_path).unwrap();
    Arc::new(ConfigStore::new(config, credentials_path))
}

fn grant(issuer: &str, expires_at: Option<i64>) -> McpOAuthGrant {
    McpOAuthGrant {
        url: "https://api.githubcopilot.com/mcp/".into(),
        issuer: issuer.into(),
        resource: "https://api.githubcopilot.com/mcp".into(),
        client_id: "client".into(),
        client_secret: None,
        token_endpoint_auth_method: "client_secret_post".into(),
        token_endpoint: "https://github.com/login/oauth/access_token".into(),
        revocation_endpoint: None,
        access_token: CONNECTOR_TOKEN.into(),
        refresh_token: None,
        expires_at,
        scopes: Vec::new(),
    }
}

#[cfg(unix)]
fn fake_gh(dir: &Path, script: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("gh");
    std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[test]
fn only_one_word_tokens_are_taken() {
    assert_eq!(
        plausible_token(&format!("  {CLI_TOKEN}\n")).as_deref(),
        Some(CLI_TOKEN)
    );
    for text in [
        "",
        "short",
        "two words here and more words",
        "gho_x\nsecond_line_0123",
    ] {
        assert_eq!(plausible_token(text), None, "{text:?}");
    }
}

#[tokio::test]
async fn the_connector_sign_in_wins_until_it_expires() {
    let dir = tempfile::tempdir().unwrap();
    let accounts = Accounts::new(store(dir.path(), Some(grant(GITHUB_ISSUER, None))));
    accounts.set_sources_for_tests(None, false);
    let token = accounts.token().await.unwrap();
    assert_eq!(
        (token.value.as_str(), token.source),
        (CONNECTOR_TOKEN, TokenSource::Connector)
    );
    assert!(!format!("{token:?}").contains(CONNECTOR_TOKEN));

    let expired = chrono::Utc::now().timestamp() + 5;
    let accounts = Accounts::new(store(dir.path(), Some(grant(GITHUB_ISSUER, Some(expired)))));
    accounts.set_sources_for_tests(None, false);
    assert!(accounts.token().await.is_none());

    let accounts = Accounts::new(store(
        dir.path(),
        Some(grant("https://accounts.google.com", None)),
    ));
    accounts.set_sources_for_tests(None, false);
    assert!(accounts.token().await.is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn the_github_cli_is_asked_once_and_again_after_a_rejection() {
    let dir = tempfile::tempdir().unwrap();
    let count = dir.path().join("count");
    let gh = fake_gh(
        dir.path(),
        &format!(
            "[ \"$*\" = \"auth token --hostname github.com\" ] || exit 2\necho x >> {}\necho {CLI_TOKEN}",
            count.display()
        ),
    );
    let accounts = Accounts::new(store(dir.path(), None));
    accounts.set_sources_for_tests(Some(gh), false);
    let token = accounts.token().await.unwrap();
    assert_eq!(
        (token.value.as_str(), token.source),
        (CLI_TOKEN, TokenSource::GithubCli)
    );
    accounts.token().await.unwrap();
    assert_eq!(std::fs::read_to_string(&count).unwrap().lines().count(), 1);
    accounts.rejected(&token).await;
    accounts.token().await.unwrap();
    assert_eq!(std::fs::read_to_string(&count).unwrap().lines().count(), 2);
}

#[cfg(unix)]
#[tokio::test]
async fn a_signed_out_cli_or_a_missing_one_gives_no_token() {
    let dir = tempfile::tempdir().unwrap();
    let gh = fake_gh(dir.path(), "echo 'no oauth token' >&2\nexit 1");
    let accounts = Accounts::new(store(dir.path(), None));
    accounts.set_sources_for_tests(Some(gh), false);
    assert!(accounts.token().await.is_none());
    accounts.set_sources_for_tests(Some(dir.path().join("missing-gh")), false);
    assert!(accounts.token().await.is_none());
}

#[test]
fn only_githubs_mcp_server_gets_the_machine_token() {
    for url in [
        "https://api.githubcopilot.com/mcp/",
        "https://api.githubcopilot.com/mcp/readonly",
        " https://api.githubcopilot.com/mcp/x/repos ",
    ] {
        assert!(is_github_mcp(url), "{url}");
    }
    for url in [
        "http://api.githubcopilot.com/mcp/",
        "https://api.githubcopilot.com:8443/mcp/",
        "https://user@api.githubcopilot.com/mcp/",
        "https://api.githubcopilot.com.example.com/mcp/",
        "https://example.com/mcp?u=https://api.githubcopilot.com",
        "not a url",
    ] {
        assert!(!is_github_mcp(url), "{url}");
    }
}
