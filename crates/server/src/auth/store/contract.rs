//! Storage contract for persisting and atomically rotating per-profile OAuth credentials.
use std::time::SystemTime;

use async_trait::async_trait;
use rushdino_common::Result;

use crate::auth::flows::OAuthTokens;

/// Persisted OAuth token state loaded for one provider profile.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StoredTokens {
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    pub expires_at: Option<i64>,
}

/// Fast change-detection stamp used by [`crate::auth::CachedTokenSource`] to skip redundant reloads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheStamp {
    pub generation: u64,
    pub mtime: SystemTime,
    pub len: u64,
}

/// Outcome of a compare-and-swap OAuth token rotation write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CasOutcome {
    /// Our refreshed token pair was persisted cleanly.
    Refreshed,
    /// Another writer rotated the refresh token concurrently; adopt its access token instead.
    Adopted(String),
}

/// Persistence contract for storing and atomically rotating per-profile OAuth credentials.
#[async_trait]
pub trait CredentialStore: Send + Sync + std::fmt::Debug {
    async fn load(&self, profile_id: &str) -> Result<Option<StoredTokens>>;
    async fn save(&self, profile_id: &str, tokens: &OAuthTokens) -> Result<()>;
    async fn save_refreshed_cas(
        &self,
        profile_id: &str,
        expected_refresh: &str,
        tokens: &OAuthTokens,
    ) -> Result<CasOutcome>;

    /// Optional fast metadata stamp for in-memory cache validation.
    async fn cache_stamp(&self) -> Option<CacheStamp> {
        None
    }
}
