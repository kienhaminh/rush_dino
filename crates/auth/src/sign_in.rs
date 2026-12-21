use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::{Duration, SystemTime},
};

use reqwest::Client;
use rushdino_common::{
    config::{ProfileSecrets, Provider, ProviderProfile},
    provider_failure::{ProviderErrorKind, ProviderFailure},
    AppError, CredentialsConfig, Result,
};

use crate::oauth_pkce::{self, anthropic, openrouter, OAuthTokens, PendingOAuthLogin};

/// Default token exchange endpoint for OpenRouter's PKCE API-key authorization flow.
pub const OPENROUTER_TOKEN_URL: &str = openrouter::TOKEN_URL;

const OPENROUTER_MAX_STATE_LENGTH: usize = 256;

const REFRESH_TIMEOUT: Duration = Duration::from_secs(15);
const STAT_TTL: Duration = Duration::from_secs(1);

/// Per-profile lock so concurrent refreshes of distinct profiles never serialize on each other.
fn profile_lock(profile_id: &str) -> Arc<tokio::sync::Mutex<()>> {
    static PROFILE_LOCKS: OnceLock<std::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> =
        OnceLock::new();
    let map = PROFILE_LOCKS.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    let mut guard = map.lock().expect("profile lock map poisoned");
    guard
        .entry(profile_id.to_owned())
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
        .clone()
}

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
    let tokens = exchange_subscription(&profile.provider_kind, pending, redirect).await?;
    let _lock = profile_lock(&profile.id).lock_owned().await;
    let _file_lock = lock_credentials(credentials_path).await?;
    let mut credentials = CredentialsConfig::load_from_path(credentials_path)?;
    let secrets = credentials.profiles.entry(profile.id.clone()).or_default();
    secrets.access_token = tokens.access_token;
    secrets.refresh_token = tokens.refresh_token;
    secrets.token_expires_at = tokens.token_expires_at;
    credentials.save_to_path(credentials_path)
}

/// Validate and exchange a sign-in before committing a new account and its credentials together.
pub async fn exchange_subscription(
    provider: &Provider,
    pending: &PendingOAuthLogin,
    redirect: &str,
) -> Result<ProfileSecrets> {
    let client = oauth_http_client()?;
    let tokens = match provider {
        Provider::OpenAI => {
            let code = oauth_pkce::extract_authorization_code(redirect, &pending.state)?;
            oauth_pkce::complete_login(&client, &code, &pending.verifier).await?
        }
        Provider::Anthropic => {
            let code = anthropic::extract_anthropic_code(redirect, &pending.verifier)?;
            anthropic::complete_anthropic_login(&client, &code, &pending.verifier).await?
        }
        other => return Err(unsupported(other)),
    };
    Ok(ProfileSecrets {
        access_token: Some(tokens.access_token),
        refresh_token: Some(tokens.refresh_token),
        token_expires_at: Some(tokens.expires_at),
        ..Default::default()
    })
}

#[derive(Debug, Clone)]
struct CachedToken {
    access_token: String,
    expires_at: Option<i64>,
    mtime: SystemTime,
    len: u64,
    checked_at: tokio::time::Instant,
    write_gen: u64,
}

/// In-memory cached OAuth token source validated against `credentials_path`'s `(mtime, len)`
/// (rate-limited to once per `STAT_TTL` while valid and unchanged in-process), so disconnecting
/// or editing `credentials.toml` takes effect without per-request disk locks or TOML parsing.
#[derive(Debug)]
pub struct CachedTokenSource {
    profile: ProviderProfile,
    credentials_path: PathBuf,
    cache: tokio::sync::RwLock<Option<CachedToken>>,
}

impl CachedTokenSource {
    pub fn new(profile: ProviderProfile, credentials_path: PathBuf) -> Self {
        Self {
            profile,
            credentials_path,
            cache: tokio::sync::RwLock::new(None),
        }
    }

    async fn credential_meta(&self) -> Option<(SystemTime, u64)> {
        let meta = tokio::fs::metadata(&self.credentials_path).await.ok()?;
        let mtime = meta.modified().ok()?;
        Some((mtime, meta.len()))
    }

    pub async fn valid_token(&self) -> Result<String> {
        let now = rushdino_common::time::unix_secs() as i64;
        let current_gen = CredentialsConfig::write_generation();
        {
            let guard = self.cache.read().await;
            if let Some(cached) = guard.as_ref() {
                if cached.write_gen == current_gen
                    && !needs_refresh(cached.expires_at, now)
                    && cached.checked_at.elapsed() < STAT_TTL
                {
                    return Ok(cached.access_token.clone());
                }
            }
        }

        let mut guard = self.cache.write().await;
        let now = rushdino_common::time::unix_secs() as i64;
        let current_gen = CredentialsConfig::write_generation();
        if let Some(cached) = guard.as_mut() {
            if cached.write_gen == current_gen && !needs_refresh(cached.expires_at, now) {
                if cached.checked_at.elapsed() < STAT_TTL {
                    return Ok(cached.access_token.clone());
                }
                if let Some((mtime, len)) = self.credential_meta().await {
                    if cached.mtime == mtime && cached.len == len {
                        cached.checked_at = tokio::time::Instant::now();
                        return Ok(cached.access_token.clone());
                    }
                }
            }
        }

        let write_gen = CredentialsConfig::write_generation();
        let mut credentials = CredentialsConfig::default();
        match valid_access_token_with_meta(&self.profile, &mut credentials, &self.credentials_path)
            .await
        {
            Ok((token, expires_at, Some((mtime, len)))) => {
                *guard = Some(CachedToken {
                    access_token: token.clone(),
                    expires_at,
                    mtime,
                    len,
                    checked_at: tokio::time::Instant::now(),
                    write_gen,
                });
                Ok(token)
            }
            Ok((token, _, None)) => {
                *guard = None;
                Ok(token)
            }
            Err(err) => {
                *guard = None;
                Err(err)
            }
        }
    }
}

/// The access token of `profile`, refreshed and stored first if it has expired.
///
/// `credentials` is replaced by what is stored at `credentials_path`, so it holds the token
/// returned. A refresh the provider refuses asks the user to sign in again.
pub(crate) async fn valid_access_token(
    profile: &ProviderProfile,
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
) -> Result<String> {
    valid_access_token_with_meta(profile, credentials, credentials_path)
        .await
        .map(|(token, _, _)| token)
}

async fn valid_access_token_with_meta(
    profile: &ProviderProfile,
    credentials: &mut CredentialsConfig,
    credentials_path: &Path,
) -> Result<(String, Option<i64>, Option<(SystemTime, u64)>)> {
    let _lock = profile_lock(&profile.id).lock_owned().await;
    let file_lock = lock_credentials(credentials_path).await?;
    if credentials_path.exists() {
        *credentials = CredentialsConfig::load_from_path(credentials_path)?;
    }
    let secrets = credentials.profiles.get(&profile.id);
    let access_token = secrets
        .and_then(|secrets| non_empty(secrets.access_token.as_deref()))
        .ok_or_else(|| not_signed_in(profile))?
        .to_owned();
    let expires_at = secrets.and_then(|secrets| secrets.token_expires_at);
    let now = rushdino_common::time::unix_secs() as i64;
    if !needs_refresh(expires_at, now) {
        let meta = file_meta_sync(credentials_path);
        return Ok((access_token, expires_at, meta));
    }
    let refresh_token = secrets
        .and_then(|secrets| non_empty(secrets.refresh_token.as_deref()))
        .ok_or_else(|| sign_in_again(profile))?
        .to_owned();
    // Release the OS config lock before awaiting remote HTTP refresh I/O; re-acquire only for the CAS write.
    drop(file_lock);
    let profile_id = profile.id.clone();
    let profile = profile.clone();
    let path = credentials_path.to_owned();
    let mut current = credentials.clone();
    // Once rotation starts, the credential owner must save its result even if the caller leaves.
    let (token, updated, meta) = tokio::spawn(async move {
        let _token_guard = _lock;
        let result = refresh_and_store(&profile, &mut current, &path, &refresh_token).await;
        if result.is_err() {
            tracing::warn!(profile_id = %profile.id, "OAuth refresh could not complete and persist");
        }
        let meta = file_meta_sync(&path);
        result.map(|token| (token, current, meta))
    })
    .await
    .map_err(|error| AppError::Agent(format!("OAuth refresh task failed: {error}")))??;
    *credentials = updated;
    let updated_expires_at = credentials
        .profiles
        .get(&profile_id)
        .and_then(|secrets| secrets.token_expires_at);
    Ok((token, updated_expires_at, meta))
}

fn needs_refresh(expires_at: Option<i64>, now: i64) -> bool {
    let refresh_before = now + 300;
    expires_at.is_some_and(|exp| exp <= refresh_before)
}

fn file_meta_sync(path: &Path) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta.modified().ok()?;
    Some((mtime, meta.len()))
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
    let _file_lock = lock_credentials(credentials_path).await?;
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

fn oauth_http_client() -> Result<Client> {
    static CLIENT: OnceLock<std::result::Result<Client, String>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            Client::builder()
                .timeout(REFRESH_TIMEOUT)
                .tcp_nodelay(true)
                .pool_idle_timeout(Some(Duration::from_secs(90)))
                .build()
                .map_err(|_| "OAuth client is unavailable".to_owned())
        })
        .clone()
        .map_err(AppError::Provider)
}

async fn refresh(provider: &Provider, refresh_token: &str) -> Result<OAuthTokens> {
    let client = oauth_http_client()?;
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

/// Starts an OpenRouter PKCE flow after validating the loopback callback URL and state.
pub fn start_openrouter(callback_url: &str, state: &str) -> Result<PendingOAuthLogin> {
    validate_openrouter_callback_url(callback_url)?;
    if state.trim().is_empty() || state.len() > OPENROUTER_MAX_STATE_LENGTH {
        return Err(AppError::Validation(
            "OpenRouter OAuth state is missing or too long".into(),
        ));
    }
    Ok(openrouter::start_openrouter_login(callback_url, state))
}

/// Validates an OpenRouter OAuth redirect URL against `pending` and exchanges its code for an
/// API key.
pub async fn complete_openrouter(
    pending: &PendingOAuthLogin,
    callback_url: &str,
    redirect_url: &str,
    token_url: Option<&str>,
) -> Result<String> {
    let code = parse_openrouter_redirect(redirect_url, callback_url, &pending.state)?;
    let endpoint = token_url.unwrap_or(OPENROUTER_TOKEN_URL);
    openrouter::exchange_openrouter_code(endpoint, &code, &pending.verifier).await
}

fn validate_openrouter_callback_url(callback_url: &str) -> Result<()> {
    let url = url::Url::parse(callback_url)
        .map_err(|_| AppError::Validation("Invalid OpenRouter OAuth callback URL".into()))?;
    let port = url.port();
    let expected = port.map(|port| format!("http://localhost:{port}/openrouter/callback"));
    if url.scheme() != "http"
        || url.host_str() != Some("localhost")
        || port.is_none_or(|port| port == 0)
        || url.username() != ""
        || url.password().is_some()
        || url.path() != "/openrouter/callback"
        || url.query().is_some()
        || url.fragment().is_some()
        || expected.as_deref() != Some(callback_url)
    {
        return Err(AppError::Validation(
            "OpenRouter OAuth callback must be http://localhost:<port>/openrouter/callback".into(),
        ));
    }
    Ok(())
}

fn parse_openrouter_redirect(
    redirect_url: &str,
    callback_url: &str,
    expected_state: &str,
) -> Result<String> {
    let (base, _) = redirect_url
        .split_once('?')
        .ok_or_else(invalid_openrouter_redirect)?;
    if base != callback_url {
        return Err(invalid_openrouter_redirect());
    }
    let url = url::Url::parse(redirect_url).map_err(|_| invalid_openrouter_redirect())?;
    if url.fragment().is_some() || url.username() != "" || url.password().is_some() {
        return Err(invalid_openrouter_redirect());
    }

    let mut code = None;
    let mut state = None;
    let mut error = None;
    let mut error_description = None;
    let mut error_uri = None;
    for (key, value) in url.query_pairs() {
        let slot = match key.as_ref() {
            "code" => &mut code,
            "state" => &mut state,
            "error" => &mut error,
            "error_description" => &mut error_description,
            "error_uri" => &mut error_uri,
            _ => return Err(invalid_openrouter_redirect()),
        };
        if slot.replace(value.into_owned()).is_some() {
            return Err(invalid_openrouter_redirect());
        }
    }

    if let Some(err) = error.and_then(|e| sanitize_oauth_param(&e)) {
        if let Some(st) = state.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            if st != expected_state {
                return Err(AppError::Validation(
                    "OpenRouter OAuth state mismatch. Start again.".into(),
                ));
            }
        }
        let detail = error_description.and_then(|d| sanitize_oauth_param(&d));
        let message = match (err.as_str(), detail) {
            ("access_denied", Some(desc)) => {
                format!("OpenRouter authorization was cancelled or denied: {desc}")
            }
            ("access_denied", None) => {
                "OpenRouter authorization was cancelled or denied.".to_owned()
            }
            (_, Some(desc)) => format!("OpenRouter authorization failed ({err}): {desc}"),
            (_, None) => format!("OpenRouter authorization failed ({err})."),
        };
        return Err(AppError::Validation(message));
    }

    let code = code
        .filter(|code| !code.is_empty())
        .ok_or_else(invalid_openrouter_redirect)?;
    let state = state
        .filter(|state| !state.is_empty())
        .ok_or_else(invalid_openrouter_redirect)?;
    if state != expected_state {
        return Err(AppError::Validation(
            "OpenRouter OAuth state mismatch. Start again.".into(),
        ));
    }
    Ok(code)
}

fn sanitize_oauth_param(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if cleaned.is_empty() {
        return None;
    }
    Some(cleaned.chars().take(160).collect())
}

fn invalid_openrouter_redirect() -> AppError {
    AppError::Validation("Invalid OpenRouter OAuth redirect URL".into())
}

fn unsupported(provider: &Provider) -> AppError {
    AppError::Validation(format!("{provider:?} does not support OAuth sign-in"))
}

#[cfg(test)]
#[path = "sign_in_tests.rs"]
mod tests;
