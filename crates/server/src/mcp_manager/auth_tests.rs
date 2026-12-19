use std::{os::unix::fs::PermissionsExt as _, path::Path};

use rushdino_common::{AppConfig, CredentialsConfig};

use super::*;

const CLI_TOKEN: &str = "gho_cli0123456789abcdef0123";

fn accounts(dir: &Path, gh_prints: Option<&str>) -> Arc<Accounts> {
    let config = dir.join("config.toml");
    let credentials = dir.join("credentials.toml");
    AppConfig::default().save_to_path(&config).unwrap();
    CredentialsConfig::default()
        .save_to_path(&credentials)
        .unwrap();
    let accounts = Arc::new(Accounts::new(Arc::new(ConfigStore::new(
        config,
        credentials,
    ))));
    let gh = gh_prints.map(|token| {
        let path = dir.join("gh");
        std::fs::write(&path, format!("#!/bin/sh\necho {token}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    });
    accounts.set_sources_for_tests(gh, false);
    accounts
}

fn github_connector(url: &str) -> McpServerConfig {
    McpServerConfig {
        name: "github".into(),
        url: url.into(),
        github_account: true,
        ..Default::default()
    }
}

fn sign_in_message(result: Result<Option<String>, AuthError>) -> String {
    match result {
        Err(AuthError::SignInRequired(SignInRequired(message))) => message,
        other => panic!("expected a sign-in request, got {:?}", other.map(|_| ())),
    }
}

#[tokio::test]
async fn githubs_connector_is_reached_as_the_machines_github_account() {
    let dir = tempfile::tempdir().unwrap();
    let accounts = accounts(dir.path(), Some(CLI_TOKEN));
    let http = reqwest::Client::new();
    let auth = McpAuth::for_server(
        &github_connector("https://api.githubcopilot.com/mcp/"),
        None,
        &http,
        None,
        Some(&accounts),
    );
    let header = auth.header().await.unwrap();
    assert_eq!(
        header.as_deref(),
        Some(format!("Bearer {CLI_TOKEN}").as_str())
    );
    // GitHub turned it down and the CLI still has the same token: another try cannot help.
    assert_eq!(auth.after_rejection(header.as_deref()).await.unwrap(), None);
}

#[tokio::test]
async fn the_machines_token_never_goes_to_another_server() {
    let dir = tempfile::tempdir().unwrap();
    let accounts = accounts(dir.path(), Some(CLI_TOKEN));
    let http = reqwest::Client::new();
    let auth = McpAuth::for_server(
        &github_connector("https://example.com/mcp/"),
        None,
        &http,
        None,
        Some(&accounts),
    );
    assert_eq!(
        sign_in_message(auth.header().await),
        crate::github::SIGN_IN_TO_GITHUB
    );
}

#[tokio::test]
async fn without_a_github_sign_in_the_connector_asks_for_one() {
    let dir = tempfile::tempdir().unwrap();
    let accounts = accounts(dir.path(), None);
    let http = reqwest::Client::new();
    let auth = McpAuth::for_server(
        &github_connector("https://api.githubcopilot.com/mcp/"),
        None,
        &http,
        None,
        Some(&accounts),
    );
    assert_eq!(
        sign_in_message(auth.header().await),
        crate::github::SIGN_IN_TO_GITHUB
    );
}
