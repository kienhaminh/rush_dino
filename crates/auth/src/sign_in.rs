use std::{path::Path, time::Duration};

use reqwest::Client;
use rushdino_common::{
    config::{Provider, ProviderProfile},
    provider_failure::{ProviderErrorKind, ProviderFailure},
    AppError, CredentialsConfig, Result,
};

use crate::oauth_pkce::{self, anthropic, OAuthTokens, PendingOAuthLogin};

/// Held while OAuth tokens are refreshed or stored, so one refresh token is spent once.
static TOKENS_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
const REFRESH_TIMEOUT: Duration = Duration::from_secs(15);

/// Whether `provider` signs in through [`start`] and [`complete`].
pub fn supports_sign_in(provider: &Provider) -> bool {
    matches!(provider, Provider::OpenAI | Provider::Anthropic)
}

/// The local port and path the provider redirects the browser to after sign-in, when it
/// sends the code there rather than showing it for the user to paste.
pub fn local_callback(provider: &Provider) -> Option<(u16, String)> {
    match provider {
        Provider::OpenAI => {
            let url = url::Url::parse(oauth_pkce::REDIRECT_URI).ok()?;
            Some((url.port()?, url.path().to_owned()))
        }
        _ => None,
    }
}

/// Starts a sign-in: the user opens `auth_url` and pastes the redirect back into [`complete`].
pub fn start(provider: &Provider) -> Result<PendingOAuthLogin> {
    match provider {
        Provider::OpenAI => Ok(oauth_pkce::start_login()),
        Provider::Anthropic => Ok(anthropic::start_anthropic_login()),
        other => Err(unsupported(other)),
    }
}

/// Exchanges the pasted `redirect` of `pending` and stores the tokens for `profile`.
pub async fn complete(
    profile: &ProviderProfile,
    pending: &PendingOAuthLogin,
    redirect: &str,
    credentials_path: &Path,
) -> Result<()> {
    let client = Client::new();
    let tokens = match profile.provider_kind {
        Provider::OpenAI => {
            let code = oauth_pkce::extract_authorization_code(redirect, &pending.state)?;
            oauth_pkce::complete_login(&client, &code, &pending.verifier).await?
        }
        Provider::Anthropic => {
            let code = anthropic::extract_anthropic_code(redirect, &pending.verifier)?;
            anthropic::complete_anthropic_login(&client, &code, &pending.verifier).await?
        }
        ref other => return Err(unsupported(other)),
    };
    let _lock = TOKENS_LOCK.lock().await;
    let _file_lock = lock_credentials(credentials_path).await?;
    let mut credentials = CredentialsConfig::load_from_path(credentials_path)?;
    let secrets = credentials.profiles.entry(profile.id.clone()).or_default();
    secrets.access_token = Some(tokens.access_token);
    secrets.refresh_token = Some(tokens.refresh_token);
    secrets.token_expires_at = Some(tokens.expires_at);
    credentials.save_to_path(credentials_path)
}

/// The access token of `profile`, refreshed and stored first if it has expired.
///
/// `credentials` is replaced by what is stored at `credentials_path`, so it holds the token
/// returned. A refresh the provider refuses asks the user to sign in again.
pub async fn valid_access_token(
    profile: &ProviderProfile,
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
) -> Result<String> {
    let _lock = TOKENS_LOCK.lock().await;
    let _file_lock = lock_credentials(credentials_path).await?;
    if credentials_path.exists() {
        *credentials = CredentialsConfig::load_from_path(credentials_path)?;
    }
    let secrets = credentials.profiles.get(&profile.id);
    let access_token = secrets
        .and_then(|secrets| non_empty(secrets.access_token.as_deref()))
        .ok_or_else(|| not_signed_in(profile))?
        .to_owned();
    let now = rushdino_common::time::unix_secs() as i64;
    let refresh_before = if profile.provider_kind == Provider::Anthropic {
        now + 300
    } else {
        now
    };
    if secrets
        .and_then(|secrets| secrets.token_expires_at)
        .is_none_or(|expires_at| expires_at > refresh_before)
    {
        return Ok(access_token);
    }
    let refresh_token = secrets
        .and_then(|secrets| non_empty(secrets.refresh_token.as_deref()))
        .ok_or_else(|| sign_in_again(profile))?
        .to_owned();
    let profile = profile.clone();
    let path = credentials_path.to_owned();
    let mut current = credentials.clone();
    // Once rotation starts, the credential owner must save its result even if the caller leaves.
    let (token, updated) = tokio::spawn(async move {
        let _token_guard = _lock;
        let _file_guard = _file_lock;
        let result = refresh_and_store(&profile, &mut current, &path, &refresh_token).await;
        if result.is_err() {
            tracing::warn!(profile_id = %profile.id, "OAuth refresh could not complete and persist");
        }
        result.map(|token| (token, current))
    })
    .await
    .map_err(|error| AppError::Agent(format!("OAuth refresh task failed: {error}")))??;
    *credentials = updated;
    Ok(token)
}

async fn refresh_and_store(
    profile: &ProviderProfile,
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
    refresh_token: &str,
) -> Result<String> {
    let tokens = refresh(&profile.provider_kind, refresh_token)
        .await
        .map_err(|_| sign_in_again(profile))?;
    if credentials_path.exists() {
        *credentials = CredentialsConfig::load_from_path(credentials_path)?;
    }
    match store_refreshed_tokens(credentials, &profile.id, refresh_token, &tokens)? {
        Stored::Refreshed => {
            credentials.save_to_path(credentials_path)?;
            Ok(tokens.access_token)
        }
        Stored::Adopted(token) => Ok(token),
    }
}

async fn lock_credentials(credentials_path: &Path) -> Result<rushdino_common::config::ConfigLock> {
    let config_path = credentials_path.with_file_name("config.toml");
    tokio::task::spawn_blocking(move || rushdino_common::config::lock_config(&config_path))
        .await
        .map_err(|error| AppError::Agent(format!("configuration lock failed: {error}")))?
}

async fn refresh(provider: &Provider, refresh_token: &str) -> Result<OAuthTokens> {
    let client = Client::builder()
        .timeout(REFRESH_TIMEOUT)
        .build()
        .map_err(|_| AppError::Provider("OAuth refresh is unavailable".into()))?;
    match provider {
        Provider::OpenAI => oauth_pkce::refresh_access_token(&client, refresh_token).await,
        Provider::Anthropic => anthropic::refresh_anthropic_token(&client, refresh_token).await,
        other => Err(unsupported(other)),
    }
}

/// What storing a refreshed token pair did.
#[derive(Debug, PartialEq, Eq)]
enum Stored {
    /// The pair is now stored for the profile.
    Refreshed,
    /// The stored refresh token had changed while this refresh ran, so another refresh won and
    /// its access token is used instead.
    Adopted(String),
}

/// Stores `tokens`, got by spending `used_refresh_token`, for `profile_id` in `credentials`.
fn store_refreshed_tokens(
    credentials: &mut CredentialsConfig,
    profile_id: &str,
    used_refresh_token: &str,
    tokens: &OAuthTokens,
) -> Result<Stored> {
    let changed = || AppError::Provider("OAuth credentials changed during refresh".into());
    let entry = credentials
        .profiles
        .get_mut(profile_id)
        .ok_or_else(changed)?;
    if entry.refresh_token.as_deref() != Some(used_refresh_token) {
        return entry
            .access_token
            .clone()
            .map(Stored::Adopted)
            .ok_or_else(changed);
    }
    entry.access_token = Some(tokens.access_token.clone());
    entry.refresh_token = Some(tokens.refresh_token.clone());
    entry.token_expires_at = Some(tokens.expires_at);
    Ok(Stored::Refreshed)
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn not_signed_in(profile: &ProviderProfile) -> AppError {
    rejected(format!(
        "'{}' is not signed in. Sign in again in Settings → Providers.",
        profile.name
    ))
}

fn sign_in_again(profile: &ProviderProfile) -> AppError {
    rejected(format!(
        "the sign-in for '{}' has expired. Sign in again in Settings → Providers.",
        profile.name
    ))
}

fn rejected(message: String) -> AppError {
    AppError::ProviderFailed(ProviderFailure {
        kind: ProviderErrorKind::Rejected,
        http_status: Some(401),
        message,
    })
}

fn unsupported(provider: &Provider) -> AppError {
    AppError::Validation(format!("{provider:?} does not support OAuth sign-in"))
}

#[cfg(test)]
#[path = "sign_in_tests.rs"]
mod tests;
