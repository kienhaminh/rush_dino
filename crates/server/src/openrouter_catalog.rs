use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};

use async_trait::async_trait;
use rushdino_common::{config::ProviderProfile, AppError, Result};
use rushdino_providers::types::ModelInfo;
use serde::{Deserialize, Serialize};

use crate::gateway_catalog::{
    cache_path, validate_gateway_base_url, CachedCatalog, CatalogSource, DiskCatalogCache,
    SnapshotMeta,
};

#[path = "openrouter_discovery.rs"]
mod discovery;
use discovery::RemoteCatalog;

const DEFAULT_BASE_URL: &str = "https://openrouter.ai/api/v1";
const CACHE_PREFIX: &str = "openrouter";

#[derive(Serialize, Deserialize)]
pub(crate) struct OpenRouterSnapshot {
    base_url: String,
    synced_at: i64,
    models: Vec<ModelInfo>,
    #[serde(default)]
    discovery_initialized: bool,
    #[serde(default)]
    free_history: HashMap<String, i64>,
}

impl SnapshotMeta for OpenRouterSnapshot {
    fn base_url(&self) -> &str {
        &self.base_url
    }
    fn synced_at(&self) -> i64 {
        self.synced_at
    }
    fn is_empty(&self) -> bool {
        self.models.is_empty()
    }
}

pub(crate) struct OpenRouterSource;
pub(crate) type OpenRouterCatalog = CachedCatalog<OpenRouterSource>;

pub(crate) fn catalog(data_dir: PathBuf) -> OpenRouterCatalog {
    CachedCatalog::new(OpenRouterSource, data_dir, Duration::from_secs(15))
}

pub(crate) fn base_url(profile: &ProviderProfile) -> Result<String> {
    validate_gateway_base_url(profile, DEFAULT_BASE_URL, "OpenRouter")
}

fn openrouter_disk_cache() -> &'static DiskCatalogCache<Arc<Vec<ModelInfo>>> {
    static CACHE: OnceLock<DiskCatalogCache<Arc<Vec<ModelInfo>>>> = OnceLock::new();
    CACHE.get_or_init(DiskCatalogCache::default)
}

pub(crate) fn cached_models(data_dir: &Path, profile: &ProviderProfile) -> Vec<ModelInfo> {
    let Ok(base) = base_url(profile) else {
        return Vec::new();
    };
    let path = cache_path(data_dir, CACHE_PREFIX, &base);
    openrouter_disk_cache()
        .get_or_load(&path, |bytes| {
            let snapshot: OpenRouterSnapshot = serde_json::from_slice(bytes).ok()?;
            (snapshot.base_url() == base && !snapshot.is_empty()).then(|| Arc::new(snapshot.models))
        })
        .map(|models| (*models).clone())
        .unwrap_or_default()
}

#[async_trait]
impl CatalogSource for OpenRouterSource {
    type Snapshot = OpenRouterSnapshot;

    fn cache_prefix(&self) -> &'static str {
        CACHE_PREFIX
    }

    fn live_source(&self) -> &'static str {
        "openrouter_api"
    }

    fn label(&self) -> &'static str {
        "OpenRouter"
    }

    fn resolve_base_url(&self, profile: &ProviderProfile) -> Result<String> {
        base_url(profile)
    }

    fn is_fresh(&self, snapshot: &Self::Snapshot) -> bool {
        snapshot.discovery_initialized && snapshot.is_fresh()
    }

    fn models_from_snapshot(&self, snapshot: &Self::Snapshot) -> Vec<ModelInfo> {
        snapshot.models.clone()
    }

    async fn fetch_snapshot(
        &self,
        client: &reqwest::Client,
        base: &str,
        previous: Option<&Self::Snapshot>,
    ) -> Result<Self::Snapshot> {
        let response = client
            .get(format!("{base}/models"))
            .send()
            .await
            .map_err(|error| {
                AppError::Provider(format!("Unable to reach OpenRouter model catalog: {error}"))
            })?;
        if !response.status().is_success() {
            return Err(AppError::Provider(format!(
                "OpenRouter catalog returned HTTP {}",
                response.status()
            )));
        }
        let remote: RemoteCatalog = response
            .json()
            .await
            .map_err(|error| {
                AppError::Provider(format!("Invalid OpenRouter model catalog response: {error}"))
            })?;
        let mut models = remote.into_models()?;
        let now = chrono::Utc::now().timestamp();
        let mut free_history = previous
            .map(|snapshot| snapshot.free_history.clone())
            .unwrap_or_default();
        discovery::annotate(
            &mut models,
            &mut free_history,
            previous.is_some_and(|snapshot| snapshot.discovery_initialized),
            now,
        );
        Ok(OpenRouterSnapshot {
            base_url: base.to_owned(),
            synced_at: now,
            models,
            discovery_initialized: true,
            free_history,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use rushdino_common::config::{AuthMethod, Provider};

    use super::*;

    #[tokio::test]
    async fn retries_when_cache_missing_even_after_recent_attempt_without_failure() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = catalog(dir.path().to_path_buf());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let app = axum::Router::new().route(
                "/models",
                axum::routing::get(|| async {
                    axum::Json(serde_json::json!({
                        "data": [{"id": "openai/gpt-4o", "name": "GPT-4o"}]
                    }))
                }),
            );
            let _ = axum::serve(listener, app).await;
        });
        let base = format!("http://{addr}");
        let profile = ProviderProfile {
            id: "or".into(),
            name: "OpenRouter".into(),
            provider_kind: Provider::OpenRouter,
            auth_method: AuthMethod::ApiKey,
            base_url: Some(base.clone()),
        };

        // Simulate a prior attempt timestamp with status.failed = false, while snapshot on disk is absent.
        {
            let ep = catalog.locks.lock_for(&base).await;
            let mut status = ep.lock().await;
            status.attempted_at = Some(Instant::now());
            status.failed = false;
        }

        let res = catalog.models(&profile, false).await.unwrap();
        assert_eq!(res.source, "openrouter_api");
        assert_eq!(res.models.len(), 1);
    }
}
