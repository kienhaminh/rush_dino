//! Shared gateway model catalog caching, `CatalogSource` abstraction, endpoint locking, URL validation, and sync loop.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Weak},
    time::{Duration, Instant, SystemTime},
};

use async_trait::async_trait;
use rushdino_common::{
    config::{Provider, ProviderProfile},
    AppConfig, AppError, Result,
};
use rushdino_providers::types::ModelInfo;
use serde::{de::DeserializeOwned, Serialize};
use tokio::sync::Mutex;

use crate::{
    mcp_manager::McpManager,
    opencode_catalog::{cached_routes, OpenCodeCatalog},
    openrouter_catalog::OpenRouterCatalog,
    runtime_state::RuntimeState,
    vercel_catalog::VercelCatalog,
    workers::WorkerSupervisor,
};

pub(crate) const REFRESH_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
pub(crate) const RETRY_EVERY: Duration = Duration::from_secs(5 * 60);

#[derive(Default)]
pub(crate) struct SyncStatus {
    pub attempted_at: Option<Instant>,
    pub failed: bool,
}

impl SyncStatus {
    pub fn retry_pending(&self) -> bool {
        self.attempted_at
            .is_some_and(|last| last.elapsed() < RETRY_EVERY)
    }
}

pub(crate) struct CatalogResult {
    pub models: Vec<ModelInfo>,
    pub source: &'static str,
}

pub(crate) struct EndpointLocks {
    pub client: reqwest::Client,
    endpoints: Mutex<HashMap<String, Arc<Mutex<SyncStatus>>>>,
}

impl EndpointLocks {
    pub fn new(timeout: Duration) -> Self {
        Self {
            client: reqwest::Client::builder()
                .timeout(timeout)
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("catalog HTTP client"),
            endpoints: Mutex::new(HashMap::new()),
        }
    }

    pub async fn lock_for(&self, base: &str) -> Arc<Mutex<SyncStatus>> {
        self.endpoints
            .lock()
            .await
            .entry(base.to_owned())
            .or_default()
            .clone()
    }
}

pub(crate) fn validate_gateway_base_url(
    profile: &ProviderProfile,
    default_url: &str,
    label: &str,
) -> Result<String> {
    let raw = profile
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(default_url)
        .trim_end_matches('/');
    let url = url::Url::parse(raw)
        .map_err(|_| AppError::Validation(format!("Invalid {label} base URL")))?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(AppError::Validation(format!(
            "{label} base URL must be an HTTP URL without credentials, query or fragment"
        )));
    }
    Ok(raw.to_owned())
}

pub(crate) fn cache_path(data_dir: &Path, prefix: &str, base: &str) -> PathBuf {
    data_dir.join("model-catalogs").join(format!(
        "{prefix}-{}.json",
        rushdino_common::digest::sha256_hex(base)
    ))
}

pub(crate) trait SnapshotMeta {
    fn base_url(&self) -> &str;
    fn synced_at(&self) -> i64;
    fn is_empty(&self) -> bool;

    fn is_fresh(&self) -> bool {
        let age = chrono::Utc::now()
            .timestamp()
            .saturating_sub(self.synced_at());
        age >= 0 && age < REFRESH_EVERY.as_secs() as i64
    }
}

pub(crate) type FileStamp = (SystemTime, u64);
type StampedCacheMap<V> = HashMap<PathBuf, (FileStamp, V)>;

pub(crate) fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta.modified().ok()?;
    Some((mtime, meta.len()))
}

pub(crate) struct DiskCatalogCache<V> {
    entries: std::sync::RwLock<StampedCacheMap<V>>,
}

impl<V> Default for DiskCatalogCache<V> {
    fn default() -> Self {
        Self {
            entries: std::sync::RwLock::new(HashMap::new()),
        }
    }
}

impl<V: Clone> DiskCatalogCache<V> {
    pub(crate) fn get_or_load(
        &self,
        path: &Path,
        parse: impl FnOnce(&[u8]) -> Option<V>,
    ) -> Option<V> {
        let Some(stamp) = file_stamp(path) else {
            self.entries
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .remove(path);
            return None;
        };
        {
            let guard = self.entries.read().unwrap_or_else(|e| e.into_inner());
            if let Some((cached_stamp, value)) = guard.get(path) {
                if *cached_stamp == stamp {
                    return Some(value.clone());
                }
            }
        }
        let bytes = std::fs::read(path).ok()?;
        let value = parse(&bytes)?;
        self.entries
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(path.to_path_buf(), (stamp, value.clone()));
        Some(value)
    }
}

pub(crate) fn read_snapshot<S: DeserializeOwned + SnapshotMeta>(
    data_dir: &Path,
    prefix: &str,
    base: &str,
) -> Option<S> {
    let bytes = std::fs::read(cache_path(data_dir, prefix, base)).ok()?;
    let snapshot: S = serde_json::from_slice(&bytes).ok()?;
    (snapshot.base_url() == base && !snapshot.is_empty()).then_some(snapshot)
}

#[async_trait]
pub(crate) trait CatalogSource: Send + Sync {
    type Snapshot: Serialize + DeserializeOwned + SnapshotMeta + Send + Sync;

    fn cache_prefix(&self) -> &'static str;
    fn live_source(&self) -> &'static str;
    fn label(&self) -> &'static str;
    fn resolve_base_url(&self, profile: &ProviderProfile) -> Result<String>;
    fn models_from_snapshot(&self, snapshot: &Self::Snapshot) -> Vec<ModelInfo>;

    fn is_fresh(&self, snapshot: &Self::Snapshot) -> bool {
        snapshot.is_fresh()
    }

    fn empty_fallback(&self, _base: &str) -> Option<CatalogResult> {
        None
    }

    async fn fetch_snapshot(
        &self,
        client: &reqwest::Client,
        base: &str,
        previous: Option<&Self::Snapshot>,
    ) -> Result<Self::Snapshot>;
}

pub(crate) struct CachedCatalog<S: CatalogSource> {
    source: S,
    data_dir: PathBuf,
    pub(crate) locks: EndpointLocks,
    snapshot_cache: std::sync::RwLock<StampedCacheMap<Arc<S::Snapshot>>>,
}

impl<S: CatalogSource> CachedCatalog<S> {
    pub(crate) fn new(source: S, data_dir: PathBuf, timeout: Duration) -> Self {
        Self {
            source,
            data_dir,
            locks: EndpointLocks::new(timeout),
            snapshot_cache: std::sync::RwLock::new(HashMap::new()),
        }
    }

    fn load_cached_snapshot(&self, prefix: &str, base: &str) -> Option<Arc<S::Snapshot>> {
        let path = cache_path(&self.data_dir, prefix, base);
        let Some(stamp) = file_stamp(&path) else {
            self.snapshot_cache
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&path);
            return None;
        };
        {
            let guard = self
                .snapshot_cache
                .read()
                .unwrap_or_else(|e| e.into_inner());
            if let Some((cached_stamp, snapshot)) = guard.get(&path) {
                if *cached_stamp == stamp {
                    return Some(snapshot.clone());
                }
            }
        }
        let snapshot = Arc::new(read_snapshot::<S::Snapshot>(&self.data_dir, prefix, base)?);
        self.snapshot_cache
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(path, (stamp, snapshot.clone()));
        Some(snapshot)
    }

    /// Returns cached models when fresh (or during retry backoff), otherwise fetches and persists atomically.
    pub async fn models(&self, profile: &ProviderProfile, force: bool) -> Result<CatalogResult> {
        let base = self.source.resolve_base_url(profile)?;
        let endpoint = self.locks.lock_for(&base).await;
        let mut status = endpoint.lock().await;
        let prefix = self.source.cache_prefix();
        let cached: Option<Arc<S::Snapshot>> = self.load_cached_snapshot(prefix, &base);
        let fresh = cached.as_deref().is_some_and(|s| self.source.is_fresh(s));
        let retry_pending = status.retry_pending();

        if !force && ((fresh && !status.failed) || (retry_pending && status.failed)) {
            if let Some(snapshot) = cached {
                return Ok(CatalogResult {
                    models: self.source.models_from_snapshot(&snapshot),
                    source: if status.failed || status.attempted_at.is_none() {
                        "cached_catalog"
                    } else {
                        self.source.live_source()
                    },
                });
            }
            if let Some(fallback) = self.source.empty_fallback(&base) {
                return Ok(fallback);
            }
            return Err(AppError::Provider(format!(
                "{} catalog unavailable; sync will retry automatically",
                self.source.label()
            )));
        }

        status.attempted_at = Some(Instant::now());
        let snapshot = match self
            .source
            .fetch_snapshot(&self.locks.client, &base, cached.as_deref())
            .await
        {
            Ok(snapshot) => snapshot,
            Err(error) => {
                status.failed = true;
                tracing::warn!(%error, profile_id = %profile.id, label = self.source.label(), "catalog sync failed");
                return self.fallback_or_err(&base, cached.as_deref(), error);
            }
        };

        let path = cache_path(&self.data_dir, prefix, &base);
        if let Err(error) =
            rushdino_common::fs_atomic::write_json_atomic_async(&path, &snapshot).await
        {
            status.failed = true;
            tracing::warn!(%error, label = self.source.label(), "unable to save model catalog");
            return self.fallback_or_err(
                &base,
                cached.as_deref(),
                AppError::Provider(format!(
                    "Unable to save {} catalog: {error}",
                    self.source.label()
                )),
            );
        }

        let snapshot = Arc::new(snapshot);
        if let Some(stamp) = file_stamp(&path) {
            self.snapshot_cache
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .insert(path, (stamp, snapshot.clone()));
        }
        status.failed = false;
        Ok(CatalogResult {
            models: self.source.models_from_snapshot(&snapshot),
            source: self.source.live_source(),
        })
    }

    fn fallback_or_err(
        &self,
        base: &str,
        cached: Option<&S::Snapshot>,
        error: AppError,
    ) -> Result<CatalogResult> {
        if let Some(snapshot) = cached {
            return Ok(CatalogResult {
                models: self.source.models_from_snapshot(snapshot),
                source: "cached_catalog",
            });
        }
        if let Some(fallback) = self.source.empty_fallback(base) {
            return Ok(fallback);
        }
        Err(error)
    }
}

pub(crate) struct GatewayCatalogs {
    pub openrouter: Arc<OpenRouterCatalog>,
    pub opencode: Arc<OpenCodeCatalog>,
    pub vercel: Arc<VercelCatalog>,
    context_windows: Arc<std::sync::RwLock<HashMap<String, u32>>>,
}

impl GatewayCatalogs {
    pub(crate) fn new(config: &AppConfig) -> Self {
        crate::opencode_catalog::seed_cached_prices(&config.data_dir);
        let context_windows = Arc::new(std::sync::RwLock::new(seed_windows_from_disk(
            &config.data_dir,
        )));
        Self {
            openrouter: Arc::new(crate::openrouter_catalog::catalog(config.data_dir.clone())),
            opencode: Arc::new(crate::opencode_catalog::catalog(
                config.data_dir.clone(),
                config.opencode_metadata_url.clone(),
            )),
            vercel: Arc::new(crate::vercel_catalog::catalog(config.data_dir.clone())),
            context_windows,
        }
    }

    pub(crate) fn context_window_lookup(&self) -> rushdino_providers::catalog::ContextWindowLookup {
        let windows = self.context_windows.clone();
        rushdino_providers::catalog::ContextWindowLookup::new(move |model_id| {
            windows
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .get(model_id.trim())
                .copied()
        })
    }

    pub(crate) async fn models(
        &self,
        profile: &ProviderProfile,
        force: bool,
    ) -> Result<Option<CatalogResult>> {
        let result = match profile.provider_kind {
            Provider::OpenRouter => self.openrouter.models(profile, force).await.map(Some)?,
            Provider::OpenCode => self.opencode.models(profile, force).await.map(Some)?,
            Provider::Vercel => self.vercel.models(profile, force).await.map(Some)?,
            Provider::OpenAI | Provider::Anthropic | Provider::Antigravity => None,
        };
        if let Some(catalog) = &result {
            record_windows(&self.context_windows, &catalog.models);
        }
        Ok(result)
    }

    pub(crate) async fn schedule_sync(
        &self,
        workers: &WorkerSupervisor,
        runtime: &Arc<RuntimeState>,
        mcp_manager: &Arc<McpManager>,
    ) {
        schedule_kind_sync(
            workers,
            &self.openrouter,
            Arc::downgrade(runtime),
            Provider::OpenRouter,
            self.context_windows.clone(),
        )
        .await;
        schedule_kind_sync(
            workers,
            &self.vercel,
            Arc::downgrade(runtime),
            Provider::Vercel,
            self.context_windows.clone(),
        )
        .await;

        let opencode = Arc::downgrade(&self.opencode);
        let mcp_weak = Arc::downgrade(mcp_manager);
        let windows = self.context_windows.clone();
        workers
            .spawn_periodic(Arc::downgrade(runtime), RETRY_EVERY, false, move |rt| {
                let opencode = opencode.clone();
                let mcp_weak = mcp_weak.clone();
                let windows = windows.clone();
                async move {
                    let Some(catalog) = opencode.upgrade() else {
                        return;
                    };
                    let config = rt.config();
                    let mut routes_changed = false;
                    for profile in config
                        .profiles
                        .iter()
                        .filter(|p| p.provider_kind == Provider::OpenCode)
                    {
                        let before = cached_routes(&config.data_dir, profile);
                        if let Ok(result) = catalog.models(profile, false).await {
                            record_windows(&windows, &result.models);
                            routes_changed |= cached_routes(&config.data_dir, profile) != before;
                        }
                    }
                    if routes_changed {
                        let mcp = mcp_weak.upgrade();
                        if let Err(error) = crate::provider_runtime::refresh_runtime_from_disk(
                            rt.as_ref(),
                            mcp.as_deref(),
                        )
                        .await
                        {
                            tracing::warn!(%error, "Unable to apply the synced OpenCode routes");
                        }
                    }
                }
            })
            .await;
    }
}

async fn schedule_kind_sync<S: CatalogSource + 'static>(
    workers: &WorkerSupervisor,
    catalog: &Arc<CachedCatalog<S>>,
    runtime: Weak<RuntimeState>,
    kind: Provider,
    windows: Arc<std::sync::RwLock<HashMap<String, u32>>>,
) {
    let catalog = Arc::downgrade(catalog);
    workers
        .spawn_periodic(runtime, RETRY_EVERY, false, move |rt| {
            let catalog = catalog.clone();
            let kind = kind.clone();
            let windows = windows.clone();
            async move {
                let Some(catalog) = catalog.upgrade() else {
                    return;
                };
                for profile in rt
                    .config()
                    .profiles
                    .iter()
                    .filter(|p| p.provider_kind == kind)
                {
                    if let Ok(result) = catalog.models(profile, false).await {
                        record_windows(&windows, &result.models);
                    }
                }
            }
        })
        .await;
}

fn record_windows(target: &std::sync::RwLock<HashMap<String, u32>>, models: &[ModelInfo]) {
    let mut map = target.write().unwrap_or_else(|e| e.into_inner());
    for model in models {
        if let Some(window) = model.context_window.filter(|w| *w > 0) {
            map.insert(model.id.trim().to_owned(), window);
        }
    }
}

fn seed_windows_from_disk(data_dir: &Path) -> HashMap<String, u32> {
    let mut map = HashMap::new();
    let Ok(entries) = std::fs::read_dir(data_dir.join("model-catalogs")) else {
        return map;
    };
    #[derive(serde::Deserialize)]
    struct DiskSnapshot {
        #[serde(default)]
        models: Vec<ModelInfo>,
    }
    for entry in entries.flatten() {
        let Ok(bytes) = std::fs::read(entry.path()) else {
            continue;
        };
        let Ok(parsed) = serde_json::from_slice::<DiskSnapshot>(&bytes) else {
            continue;
        };
        for model in parsed.models {
            if let Some(window) = model.context_window.filter(|w| *w > 0) {
                map.insert(model.id.trim().to_owned(), window);
            }
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeds_and_records_gateway_context_windows_into_lookup() {
        let dir = tempfile::tempdir().unwrap();
        let catalog_dir = dir.path().join("model-catalogs");
        std::fs::create_dir_all(&catalog_dir).unwrap();
        std::fs::write(
            catalog_dir.join("openrouter-seed.json"),
            serde_json::json!({
                "models": [
                    { "id": "openrouter/disk-small", "context_window": 32000 },
                    { "id": "openrouter/disk-no-window" }
                ]
            })
            .to_string(),
        )
        .unwrap();

        let config = AppConfig {
            data_dir: dir.path().to_path_buf(),
            ..Default::default()
        };
        let catalogs = GatewayCatalogs::new(&config);
        let lookup = catalogs.context_window_lookup();
        assert_eq!(lookup.resolve("openrouter/disk-small"), Some(32_000));
        assert_eq!(lookup.resolve("openrouter/disk-no-window"), None);

        record_windows(
            &catalogs.context_windows,
            &[ModelInfo {
                id: "openrouter/live-large".to_owned(),
                name: None,
                description: None,
                context_window: Some(512_000),
                is_reasoning: None,
                openrouter: None,
                is_free: None,
                released_at: None,
            }],
        );
        assert_eq!(lookup.resolve("openrouter/live-large"), Some(512_000));
    }
}
