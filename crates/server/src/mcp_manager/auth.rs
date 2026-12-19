//! The `Authorization` header of requests to one MCP server: none, a fixed header from
//! `config.toml`, the bearer token of the operator's OAuth sign-in, renewed before it
//! expires and once more when the server turns it down, or the token of the GitHub account
//! signed in on this machine.

use std::sync::Arc;

use rushdino_common::{config::McpOAuthGrant, CredentialsConfig, McpServerConfig};
use tracing::{info, warn};

use super::oauth::{self, RefreshError};
use crate::{config_store::ConfigStore, github::account::Accounts};

/// Called with the saved credentials after a refresh, so secrets stay redacted.
pub(crate) type CredentialsSaved = Arc<dyn Fn(&CredentialsConfig) + Send + Sync>;

/// Only signing in again lets RushDino reach the server.
#[derive(Debug, Clone)]
pub(crate) struct SignInRequired(pub String);

impl std::fmt::Display for SignInRequired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SignInRequired {}

/// Why no header could be had.
#[derive(Debug)]
pub(super) enum AuthError {
    SignInRequired(SignInRequired),
    Other(anyhow::Error),
}

#[derive(Clone)]
pub(super) enum McpAuth {
    None,
    Header(String),
    OAuth(Arc<OAuthTokens>),
    /// The GitHub account this machine has; `None` when the server reads none.
    GithubAccount(Option<Arc<Accounts>>),
}

impl McpAuth {
    pub(super) fn for_server(
        config: &McpServerConfig,
        store: Option<&Arc<ConfigStore>>,
        http: &reqwest::Client,
        saved: Option<CredentialsSaved>,
        github: Option<&Arc<Accounts>>,
    ) -> Self {
        if config.github_account {
            let github_mcp = crate::github::account::is_github_mcp(&config.url);
            return Self::GithubAccount(github.filter(|_| github_mcp).cloned());
        }
        if config.oauth {
            if let Some(store) = store {
                return Self::OAuth(Arc::new(OAuthTokens {
                    server: config.name.clone(),
                    url: config.url.clone(),
                    store: Arc::clone(store),
                    http: http.clone(),
                    refreshing: tokio::sync::Mutex::new(()),
                    saved,
                }));
            }
        }
        match config.auth_header.as_deref().map(str::trim) {
            Some(header) if !header.is_empty() => Self::Header(header.to_owned()),
            _ => Self::None,
        }
    }

    /// The header for the next request.
    pub(super) async fn header(&self) -> Result<Option<String>, AuthError> {
        match self {
            Self::None => Ok(None),
            Self::Header(header) => Ok(Some(header.clone())),
            Self::OAuth(tokens) => tokens.bearer().await.map(Some),
            Self::GithubAccount(accounts) => github_bearer(accounts.as_deref()).await.map(Some),
        }
    }

    /// After the server answered 401 to a request that carried `used`: a header worth one
    /// more try, or `None` when another try cannot help.
    pub(super) async fn after_rejection(
        &self,
        used: Option<&str>,
    ) -> Result<Option<String>, AuthError> {
        match self {
            Self::None | Self::Header(_) => Ok(None),
            Self::OAuth(tokens) => tokens.renew_after_rejection(used).await.map(Some),
            Self::GithubAccount(accounts) => {
                let Some(accounts) = accounts else {
                    return Ok(None);
                };
                if let Some(token) = accounts.token().await {
                    accounts.rejected(&token).await;
                }
                let renewed = github_bearer(Some(accounts)).await?;
                Ok((used != Some(renewed.as_str())).then_some(renewed))
            }
        }
    }
}

/// The bearer token of the GitHub account this machine has (see [`Accounts`]).
async fn github_bearer(accounts: Option<&Accounts>) -> Result<String, AuthError> {
    match accounts {
        Some(accounts) => match accounts.token().await {
            Some(token) => Ok(format!("Bearer {}", token.value)),
            None => Err(AuthError::SignInRequired(SignInRequired(
                crate::github::SIGN_IN_TO_GITHUB.to_owned(),
            ))),
        },
        None => Err(AuthError::SignInRequired(SignInRequired(
            crate::github::SIGN_IN_TO_GITHUB.to_owned(),
        ))),
    }
}

/// The access token of one connector's sign-in, kept in `credentials.toml`.
pub(super) struct OAuthTokens {
    server: String,
    url: String,
    store: Arc<ConfigStore>,
    http: reqwest::Client,
    /// One refresh at a time; the others then read its result.
    refreshing: tokio::sync::Mutex<()>,
    saved: Option<CredentialsSaved>,
}

impl OAuthTokens {
    async fn bearer(&self) -> Result<String, AuthError> {
        let grant = self.grant()?;
        if oauth::fresh(&grant, now()) {
            return Ok(bearer(&grant));
        }
        self.renew(&grant.access_token).await
    }

    async fn renew_after_rejection(&self, used: Option<&str>) -> Result<String, AuthError> {
        let grant = self.grant()?;
        let current = bearer(&grant);
        if used.is_some_and(|used| used != current) && oauth::fresh(&grant, now()) {
            // Another request renewed it meanwhile.
            return Ok(current);
        }
        self.renew(&grant.access_token).await
    }

    /// Exchanges the refresh token for a new access token, unless `stale` was replaced while
    /// this waited its turn.
    async fn renew(&self, stale: &str) -> Result<String, AuthError> {
        let _turn = self.refreshing.lock().await;
        let grant = self.grant()?;
        if grant.access_token != stale && oauth::fresh(&grant, now()) {
            return Ok(bearer(&grant));
        }
        let renewed = match oauth::refresh(&self.http, &grant, now()).await {
            Ok(renewed) => renewed,
            Err(RefreshError::SignInRequired(reason)) => {
                warn!(server = %self.server, %reason, "mcp: sign-in can no longer be renewed");
                return Err(AuthError::SignInRequired(SignInRequired(format!(
                    "sign in to '{}' again: {reason}",
                    self.server
                ))));
            }
            Err(RefreshError::Other(err)) => return Err(AuthError::Other(err)),
        };
        let guard = self
            .store
            .lock_write()
            .await
            .map_err(|err| AuthError::Other(err.into()))?;
        let mut credentials = guard
            .load_credentials()
            .map_err(|err| AuthError::Other(err.into()))?;
        match credentials.mcp_oauth.get_mut(&self.server) {
            // Signed out or in again meanwhile: that sign-in wins.
            Some(current)
                if current.url == self.url && current.access_token == grant.access_token =>
            {
                *current = renewed.clone();
            }
            _ => {
                drop(guard);
                return Err(AuthError::SignInRequired(SignInRequired(format!(
                    "the sign-in to '{}' changed while it was being renewed",
                    self.server
                ))));
            }
        }
        guard
            .save_credentials(&credentials)
            .map_err(|err| AuthError::Other(err.into()))?;
        drop(guard);
        if let Some(saved) = &self.saved {
            saved(&credentials);
        }
        info!(server = %self.server, "mcp: renewed the sign-in");
        Ok(bearer(&renewed))
    }

    fn grant(&self) -> Result<McpOAuthGrant, AuthError> {
        let credentials = self
            .store
            .load_credentials_cached()
            .map_err(|err| AuthError::Other(err.into()))?;
        match credentials.mcp_oauth.get(&self.server) {
            Some(grant) if grant.url == self.url && !grant.access_token.is_empty() => {
                Ok(grant.clone())
            }
            Some(_) => Err(AuthError::SignInRequired(SignInRequired(format!(
                "sign in to '{}' again: its address changed",
                self.server
            )))),
            None => Err(AuthError::SignInRequired(SignInRequired(format!(
                "sign in to '{}' to use it",
                self.server
            )))),
        }
    }
}

fn bearer(grant: &McpOAuthGrant) -> String {
    format!("Bearer {}", grant.access_token)
}

pub(super) fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

#[cfg(all(test, unix))]
#[path = "auth_tests.rs"]
mod tests;
