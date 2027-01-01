//! High-level provider sign-in facade dispatching to per-provider OAuth flows.
use std::path::Path;

use rushdino_common::{
    AppError, Result,
    config::{ProfileSecrets, Provider, ProviderProfile},
};

use super::{
    flows::{OAuthTokens, PendingOAuthLogin, anthropic, openai, openrouter},
    store::{CredentialStore, FileCredentialStore},
};

pub use crate::constants::OPENROUTER_TOKEN_URL;

/// Whether `provider` signs in through [`start`] and [`complete`].
pub fn supports_sign_in(provider: &Provider) -> bool {
    matches!(provider, Provider::OpenAI | Provider::Anthropic)
}

/// Loopback `(port, path)` the provider redirects to after sign-in, when applicable.
pub fn local_callback(provider: &Provider) -> Option<(u16, String)> {
    match provider {
        Provider::OpenAI => {
            let url = url::Url::parse(openai::REDIRECT_URI).ok()?;
            Some((url.port()?, url.path().to_owned()))
        }
        _ => None,
    }
}

/// Starts an OAuth PKCE browser sign-in flow for `provider`.
pub fn start(provider: &Provider) -> Result<PendingOAuthLogin> {
    match provider {
        Provider::OpenAI => Ok(openai::start_login()),
        Provider::Anthropic => Ok(anthropic::start_login()),
        other => Err(unsupported(other)),
    }
}

/// Validates and exchanges a redirect input into [`ProfileSecrets`] without persisting yet.
pub async fn exchange_subscription(
    provider: &Provider,
    pending: &PendingOAuthLogin,
    redirect: &str,
) -> Result<ProfileSecrets> {
    let tokens = exchange_tokens(provider, pending, redirect).await?;
    Ok(ProfileSecrets {
        access_token: Some(tokens.access_token),
        refresh_token: Some(tokens.refresh_token),
        token_expires_at: Some(tokens.expires_at),
        ..Default::default()
    })
}

/// Exchanges a redirect input and saves the resulting tokens for `profile` at `credentials_path`.
pub async fn complete(
    profile: &ProviderProfile,
    pending: &PendingOAuthLogin,
    redirect: &str,
    credentials_path: &Path,
) -> Result<()> {
    let tokens = exchange_tokens(&profile.provider_kind, pending, redirect).await?;
    let store = FileCredentialStore::new(credentials_path.to_owned());
    store.save(&profile.id, &tokens).await
}

/// Starts an OpenRouter PKCE API-key authorization flow.
pub fn start_openrouter(callback_url: &str, state: &str) -> Result<PendingOAuthLogin> {
    openrouter::start_login(callback_url, state)
}

/// Validates an OpenRouter redirect URL and exchanges its code for an API key.
pub async fn complete_openrouter(
    pending: &PendingOAuthLogin,
    callback_url: &str,
    redirect_url: &str,
    token_url: Option<&str>,
) -> Result<String> {
    openrouter::complete_login(pending, callback_url, redirect_url, token_url).await
}

async fn exchange_tokens(
    provider: &Provider,
    pending: &PendingOAuthLogin,
    redirect: &str,
) -> Result<OAuthTokens> {
    match provider {
        Provider::OpenAI => {
            let code = openai::extract_code(redirect, &pending.state)?;
            openai::exchange_code(&code, &pending.verifier).await
        }
        Provider::Anthropic => {
            let code = anthropic::extract_code(redirect, &pending.verifier)?;
            anthropic::exchange_code(&code, &pending.verifier).await
        }
        other => Err(unsupported(other)),
    }
}

fn unsupported(provider: &Provider) -> AppError {
    AppError::Validation(format!("{provider:?} does not support OAuth sign-in"))
}
