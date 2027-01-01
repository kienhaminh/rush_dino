//! File-backed [`CredentialStore`] storing OAuth tokens in `credentials.toml` under an OS lock.
use std::path::{Path, PathBuf};

use async_trait::async_trait;
use rushdino_common::{AppError, CredentialsConfig, Result};

use super::{CacheStamp, CasOutcome, CredentialStore, StoredTokens};
use crate::auth::flows::OAuthTokens;

/// Local `credentials.toml` implementation of [`CredentialStore`].
#[derive(Debug, Clone)]
pub struct FileCredentialStore {
    credentials_path: PathBuf,
}

impl FileCredentialStore {
    pub fn new(credentials_path: PathBuf) -> Self {
        Self { credentials_path }
    }

    pub fn path(&self) -> &Path {
        &self.credentials_path
    }

    fn load_or_default(&self) -> Result<CredentialsConfig> {
        if self.credentials_path.exists() {
            CredentialsConfig::load_from_path(&self.credentials_path)
        } else {
            Ok(CredentialsConfig::default())
        }
    }
}

#[async_trait]
impl CredentialStore for FileCredentialStore {
    async fn load(&self, profile_id: &str) -> Result<Option<StoredTokens>> {
        let _lock = lock_credentials(&self.credentials_path).await?;
        if !self.credentials_path.exists() {
            return Ok(None);
        }
        let credentials = CredentialsConfig::load_from_path(&self.credentials_path)?;
        Ok(credentials
            .profiles
            .get(profile_id)
            .map(|secrets| StoredTokens {
                access_token: non_empty(secrets.access_token.as_deref()),
                refresh_token: non_empty(secrets.refresh_token.as_deref()),
                expires_at: secrets.token_expires_at,
            }))
    }

    async fn save(&self, profile_id: &str, tokens: &OAuthTokens) -> Result<()> {
        let _lock = lock_credentials(&self.credentials_path).await?;
        let mut credentials = self.load_or_default()?;
        let entry = credentials
            .profiles
            .entry(profile_id.to_owned())
            .or_default();
        entry.access_token = Some(tokens.access_token.clone());
        entry.refresh_token = Some(tokens.refresh_token.clone());
        entry.token_expires_at = Some(tokens.expires_at);
        credentials.save_to_path(&self.credentials_path)
    }

    async fn save_refreshed_cas(
        &self,
        profile_id: &str,
        expected_refresh: &str,
        tokens: &OAuthTokens,
    ) -> Result<CasOutcome> {
        let _lock = lock_credentials(&self.credentials_path).await?;
        let mut credentials = self.load_or_default()?;
        let changed = || AppError::Provider("OAuth credentials changed during refresh".into());
        let entry = credentials
            .profiles
            .get_mut(profile_id)
            .ok_or_else(changed)?;
        if entry.refresh_token.as_deref() != Some(expected_refresh) {
            return non_empty(entry.access_token.as_deref())
                .map(CasOutcome::Adopted)
                .ok_or_else(changed);
        }
        entry.access_token = Some(tokens.access_token.clone());
        entry.refresh_token = Some(tokens.refresh_token.clone());
        entry.token_expires_at = Some(tokens.expires_at);
        credentials.save_to_path(&self.credentials_path)?;
        Ok(CasOutcome::Refreshed)
    }

    async fn cache_stamp(&self) -> Option<CacheStamp> {
        let meta = tokio::fs::metadata(&self.credentials_path).await.ok()?;
        let mtime = meta.modified().ok()?;
        Some(CacheStamp {
            generation: CredentialsConfig::write_generation(),
            mtime,
            len: meta.len(),
        })
    }
}

async fn lock_credentials(credentials_path: &Path) -> Result<rushdino_common::config::ConfigLock> {
    let config_path = credentials_path.with_file_name("config.toml");
    tokio::task::spawn_blocking(move || rushdino_common::config::lock_config(&config_path))
        .await
        .map_err(|e| AppError::Agent(format!("configuration lock failed: {e}")))?
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}
