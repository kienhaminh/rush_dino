//! Which GitHub account RushDino acts as: the one already on this machine. In order:
//! `RUSHDINO_GITHUB_TOKEN` when the operator set it, an older GitHub connector's OAuth
//! sign-in, then the GitHub CLI's (`gh auth token`). Nothing here stores a token of its own;
//! signing in goes through the CLI too (see `super::login`).

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};

use serde::Serialize;

use crate::{config_store::ConfigStore, mcp_manager::connectors::GITHUB_ISSUER};

pub(crate) const TOKEN_ENV: &str = "RUSHDINO_GITHUB_TOKEN";
const GH_TIMEOUT: Duration = Duration::from_secs(10);
/// How long the CLI's token is reused before asking `gh` again.
const GH_KEEP: Duration = Duration::from_secs(10 * 60);
/// How long "the CLI has no sign-in" is believed before asking again.
const GH_RETRY: Duration = Duration::from_secs(30);
/// A connector token this close to expiry is not used.
const EXPIRY_MARGIN_SECS: i64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenSource {
    Environment,
    Connector,
    GithubCli,
}

#[derive(Clone)]
pub struct Token {
    pub(crate) value: String,
    pub source: TokenSource,
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Token")
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

pub(crate) struct Accounts {
    store: Arc<ConfigStore>,
    /// The `gh` program to ask, or `None` to never ask it.
    gh: RwLock<Option<PathBuf>>,
    /// The CLI's last answer and when it came.
    cached: tokio::sync::Mutex<Option<(Option<String>, Instant)>>,
    /// Read `RUSHDINO_GITHUB_TOKEN`.
    env: RwLock<bool>,
}

impl Accounts {
    pub(crate) fn new(store: Arc<ConfigStore>) -> Self {
        // Test builds never read the machine's own GitHub sign-in.
        let machine = !cfg!(feature = "test-support");
        Self {
            store,
            gh: RwLock::new(machine.then(|| PathBuf::from("gh"))),
            cached: tokio::sync::Mutex::new(None),
            env: RwLock::new(machine),
        }
    }

    /// The token to use now, if this machine has one.
    pub(crate) async fn token(&self) -> Option<Token> {
        let token = |value, source| Some(Token { value, source });
        if *self.env.read().unwrap_or_else(|e| e.into_inner()) {
            if let Some(value) = plausible_token(&std::env::var(TOKEN_ENV).unwrap_or_default()) {
                return token(value, TokenSource::Environment);
            }
        }
        if let Some(value) = self.connector() {
            return token(value, TokenSource::Connector);
        }
        if let Some(value) = self.github_cli().await {
            return token(value, TokenSource::GithubCli);
        }
        None
    }

    /// GitHub turned `token` down: ask the CLI again next time instead of reusing it.
    pub(crate) async fn rejected(&self, token: &Token) {
        if token.source == TokenSource::GithubCli {
            *self.cached.lock().await = None;
        }
    }

    /// The GitHub connector's access token, while it has not expired.
    fn connector(&self) -> Option<String> {
        let credentials = self.store.load_credentials_cached().ok()?;
        let now = chrono::Utc::now().timestamp();
        credentials
            .mcp_oauth
            .values()
            .find(|grant| {
                grant.issuer == GITHUB_ISSUER
                    && grant
                        .expires_at
                        .is_none_or(|at| at > now + EXPIRY_MARGIN_SECS)
            })
            .and_then(|grant| plausible_token(&grant.access_token))
    }

    async fn github_cli(&self) -> Option<String> {
        let program = self.gh.read().unwrap_or_else(|e| e.into_inner()).clone()?;
        let mut cached = self.cached.lock().await;
        if let Some((token, at)) = cached.as_ref() {
            let keep = if token.is_some() { GH_KEEP } else { GH_RETRY };
            if at.elapsed() < keep {
                return token.clone();
            }
        }
        let token = gh_auth_token(&program).await;
        *cached = Some((token.clone(), Instant::now()));
        token
    }

    /// The GitHub CLI to ask, unless this server never asks it.
    pub(crate) fn gh_program(&self) -> Option<PathBuf> {
        self.gh.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Forgets the CLI's last answer, such as after it signed in.
    pub(crate) async fn forget_cli_answer(&self) {
        *self.cached.lock().await = None;
    }

    /// Which sources to read; tests point `gh` at a script or turn it off.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn set_sources_for_tests(&self, gh: Option<PathBuf>, env: bool) {
        *self.gh.write().unwrap_or_else(|e| e.into_inner()) = gh;
        *self.env.write().unwrap_or_else(|e| e.into_inner()) = env;
        if let Ok(mut cached) = self.cached.try_lock() {
            *cached = None;
        }
    }
}

/// Whether `url` is GitHub's own MCP server, the only one the machine's GitHub token goes to.
pub(crate) fn is_github_mcp(url: &str) -> bool {
    url::Url::parse(url.trim()).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str() == Some("api.githubcopilot.com")
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
    })
}

/// What `gh auth token` prints for github.com: its stored token, or `GH_TOKEN` / `GITHUB_TOKEN`.
async fn gh_auth_token(program: &Path) -> Option<String> {
    let mut command = tokio::process::Command::new(program);
    command
        .args(["auth", "token", "--hostname", "github.com"])
        .env("PATH", rushdino_agent::shell_runner::shell_path())
        .env("GH_PROMPT_DISABLED", "1")
        .env("NO_COLOR", "1")
        .env_remove(rushdino_common::config::API_SECRET_ENV)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(GH_TIMEOUT, command.output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }
    plausible_token(&String::from_utf8_lossy(&output.stdout))
}

/// GitHub's tokens are one word of letters, digits and underscores (`gho_…`, `github_pat_…`,
/// 40 hex digits).
fn plausible_token(text: &str) -> Option<String> {
    let token = text.trim();
    ((20..=255).contains(&token.len())
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_'))
    .then(|| token.to_owned())
}

#[cfg(test)]
#[path = "account_tests.rs"]
mod tests;
