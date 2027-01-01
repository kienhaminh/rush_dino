//! Cached OAuth access-token resolution with proactive refresh and cancellation-safe rotation.
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, OnceLock},
};

use async_trait::async_trait;
use rushdino_common::{
    AppError, CredentialsConfig, Result,
    config::{Provider, ProviderProfile},
    provider_failure::{ProviderErrorKind, ProviderFailure},
};
use tokio::{sync::RwLock, time::Instant};

use crate::{
    auth::{
        flows::{OAuthTokens, anthropic, openai},
        store::{CacheStamp, CasOutcome, CredentialStore, FileCredentialStore},
    },
    constants::{CACHE_STAT_TTL as STAT_TTL, REFRESH_WINDOW_SECS},
};

/// Refreshes an OAuth access token for a provider using its stored refresh token.
#[async_trait]
pub trait TokenRefresher: Send + Sync {
    async fn refresh(&self, provider: &Provider, refresh_token: &str) -> Result<OAuthTokens>;
}

/// Default live HTTP [`TokenRefresher`] delegating to `flows::openai` and `flows::anthropic`.
#[derive(Debug, Default)]
pub struct OAuthRefresher;

#[async_trait]
impl TokenRefresher for OAuthRefresher {
    async fn refresh(&self, provider: &Provider, refresh_token: &str) -> Result<OAuthTokens> {
        match provider {
            Provider::OpenAI => openai::refresh_token(refresh_token).await,
            Provider::Anthropic => anthropic::refresh_token(refresh_token).await,
            other => Err(AppError::Validation(format!(
                "{other:?} does not support OAuth token refresh"
            ))),
        }
    }
}

/// Returns `true` when `expires_at` is within the proactive refresh window (5 minutes).
pub fn needs_refresh(expires_at: Option<i64>, now: i64) -> bool {
    expires_at.is_some_and(|exp| exp <= now + REFRESH_WINDOW_SECS)
}

#[derive(Debug, Clone)]
struct CachedToken {
    access_token: String,
    expires_at: Option<i64>,
    stamp: Option<CacheStamp>,
    checked_at: Instant,
}

/// In-memory cached OAuth token source backed by a pluggable [`CredentialStore`].
pub struct CachedTokenSource {
    profile: ProviderProfile,
    store: Arc<dyn CredentialStore>,
    refresher: Arc<dyn TokenRefresher>,
    cache: RwLock<Option<CachedToken>>,
}

impl std::fmt::Debug for CachedTokenSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CachedTokenSource")
            .field("profile", &self.profile.id)
            .field("store", &self.store)
            .finish()
    }
}

impl CachedTokenSource {
    /// Creates a token source backed by local `credentials.toml`.
    pub fn new(profile: ProviderProfile, credentials_path: PathBuf) -> Self {
        Self::with_store(
            profile,
            Arc::new(FileCredentialStore::new(credentials_path)),
        )
    }

    /// Creates a token source backed by any [`CredentialStore`] (e.g. local file or DB).
    pub fn with_store(profile: ProviderProfile, store: Arc<dyn CredentialStore>) -> Self {
        Self::with_store_and_refresher(profile, store, Arc::new(OAuthRefresher))
    }

    /// Creates a token source with an injected [`TokenRefresher`] (useful for testing).
    pub fn with_store_and_refresher(
        profile: ProviderProfile,
        store: Arc<dyn CredentialStore>,
        refresher: Arc<dyn TokenRefresher>,
    ) -> Self {
        Self {
            profile,
            store,
            refresher,
            cache: RwLock::new(None),
        }
    }

    /// Returns a valid access token, refreshing and atomically persisting when within the refresh
    /// window.
    pub async fn valid_token(&self) -> Result<String> {
        let now = rushdino_common::time::unix_secs() as i64;
        let current_gen = CredentialsConfig::write_generation();

        {
            let guard = self.cache.read().await;
            if let Some(cached) = guard.as_ref()
                && cache_is_fresh(cached, now, current_gen)
            {
                return Ok(cached.access_token.clone());
            }
        }

        let mut guard = self.cache.write().await;
        let now = rushdino_common::time::unix_secs() as i64;
        let current_gen = CredentialsConfig::write_generation();
        if let Some(cached) = guard.as_mut()
            && !needs_refresh(cached.expires_at, now)
        {
            if cache_is_fresh(cached, now, current_gen) {
                return Ok(cached.access_token.clone());
            }
            if let (Some(prev), Some(curr)) = (&cached.stamp, self.store.cache_stamp().await)
                && prev.mtime == curr.mtime
                && prev.len == curr.len
                && prev.generation == curr.generation
            {
                cached.checked_at = Instant::now();
                return Ok(cached.access_token.clone());
            }
        }

        match self.load_or_refresh().await {
            Ok((token, expires_at)) => {
                let stamp = self.store.cache_stamp().await;
                *guard = Some(CachedToken {
                    access_token: token.clone(),
                    expires_at,
                    stamp,
                    checked_at: Instant::now(),
                });
                Ok(token)
            }
            Err(err) => {
                *guard = None;
                Err(err)
            }
        }
    }

    async fn load_or_refresh(&self) -> Result<(String, Option<i64>)> {
        let lock = profile_lock(&self.profile.id).lock_owned().await;
        let stored = self
            .store
            .load(&self.profile.id)
            .await?
            .ok_or_else(|| not_signed_in(&self.profile))?;
        let access_token = stored
            .access_token
            .ok_or_else(|| not_signed_in(&self.profile))?;

        let now = rushdino_common::time::unix_secs() as i64;
        if !needs_refresh(stored.expires_at, now) {
            return Ok((access_token, stored.expires_at));
        }

        let refresh_token = stored
            .refresh_token
            .ok_or_else(|| sign_in_again(&self.profile))?;

        // Run rotation in a detached task so cancelling the caller never drops a rotated token.
        let profile = self.profile.clone();
        let store = Arc::clone(&self.store);
        let refresher = Arc::clone(&self.refresher);
        tokio::spawn(async move {
            let _guard = lock;
            let refreshed = refresher
                .refresh(&profile.provider_kind, &refresh_token)
                .await
                .map_err(|_| sign_in_again(&profile))?;
            match store
                .save_refreshed_cas(&profile.id, &refresh_token, &refreshed)
                .await?
            {
                CasOutcome::Refreshed => Ok((refreshed.access_token, Some(refreshed.expires_at))),
                CasOutcome::Adopted(adopted_access) => {
                    let latest_exp = store
                        .load(&profile.id)
                        .await
                        .ok()
                        .flatten()
                        .and_then(|s| s.expires_at);
                    Ok((adopted_access, latest_exp))
                }
            }
        })
        .await
        .map_err(|e| AppError::Agent(format!("OAuth refresh task failed: {e}")))?
    }
}

fn cache_is_fresh(cached: &CachedToken, now: i64, current_gen: u64) -> bool {
    !needs_refresh(cached.expires_at, now)
        && cached.checked_at.elapsed() < STAT_TTL
        && cached
            .stamp
            .as_ref()
            .is_some_and(|stamp| stamp.generation == current_gen)
}

fn profile_lock(profile_id: &str) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: OnceLock<std::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> =
        OnceLock::new();
    let map = LOCKS.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    guard
        .entry(profile_id.to_owned())
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
        .clone()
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
