//! Vercel AI Gateway model catalog: the gateway's `GET {base}/models`, cached per base URL so
//! an outage keeps the last good list.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};

use async_trait::async_trait;
use rushdino_common::{config::ProviderProfile, AppError, Result};
use rushdino_providers::{types::ModelInfo, VERCEL_BASE_URL};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::gateway_catalog::{
    cache_path, validate_gateway_base_url, CachedCatalog, CatalogSource, DiskCatalogCache,
    SnapshotMeta,
};

const CACHE_PREFIX: &str = "vercel";

#[derive(Serialize, Deserialize)]
pub(crate) struct VercelSnapshot {
    base_url: String,
    synced_at: i64,
    models: Vec<ModelInfo>,
}

impl SnapshotMeta for VercelSnapshot {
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

#[derive(Deserialize)]
struct RemoteCatalog {
    data: Vec<RemoteModel>,
}

#[derive(Deserialize)]
struct RemoteModel {
    id: String,
    name: Option<String>,
    description: Option<String>,
    context_window: Option<u32>,
    /// `language`, `embedding`, `image`, …; only language models can chat.
    #[serde(rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    pricing: Option<HashMap<String, Value>>,
    /// Release date in Unix seconds; `created` is the same for every model.
    released: Option<i64>,
}

impl RemoteModel {
    fn into_model(self) -> Option<ModelInfo> {
        if self.kind.as_deref() != Some("language") || self.id.trim().is_empty() {
            return None;
        }
        let is_free = self.pricing.as_ref().map(|pricing| {
            ["input", "output"].iter().all(|key| {
                pricing
                    .get(*key)
                    .and_then(|value| match value {
                        Value::String(raw) => raw.parse::<f64>().ok(),
                        Value::Number(raw) => raw.as_f64(),
                        _ => None,
                    })
                    .is_some_and(|price| price == 0.0)
            })
        });
        Some(ModelInfo {
            id: self.id,
            name: self.name,
            description: self.description,
            context_window: self.context_window,
            is_reasoning: Some(self.tags.iter().any(|tag| tag == "reasoning")),
            openrouter: None,
            is_free: Some(is_free.unwrap_or(false)),
            released_at: self.released,
        })
    }
}

pub(crate) struct VercelSource;
pub(crate) type VercelCatalog = CachedCatalog<VercelSource>;

pub(crate) fn catalog(data_dir: PathBuf) -> VercelCatalog {
    CachedCatalog::new(VercelSource, data_dir, Duration::from_secs(15))
}

pub(crate) fn base_url(profile: &ProviderProfile) -> Result<String> {
    validate_gateway_base_url(profile, VERCEL_BASE_URL, "Vercel AI Gateway")
}

fn vercel_disk_cache() -> &'static DiskCatalogCache<Arc<Vec<ModelInfo>>> {
    static CACHE: OnceLock<DiskCatalogCache<Arc<Vec<ModelInfo>>>> = OnceLock::new();
    CACHE.get_or_init(DiskCatalogCache::default)
}

pub(crate) fn cached_models(data_dir: &Path, profile: &ProviderProfile) -> Vec<ModelInfo> {
    let Ok(base) = base_url(profile) else {
        return Vec::new();
    };
    let path = cache_path(data_dir, CACHE_PREFIX, &base);
    vercel_disk_cache()
        .get_or_load(&path, |bytes| {
            let snapshot: VercelSnapshot = serde_json::from_slice(bytes).ok()?;
            (snapshot.base_url() == base && !snapshot.is_empty()).then(|| Arc::new(snapshot.models))
        })
        .map(|models| (*models).clone())
        .unwrap_or_default()
}

#[async_trait]
impl CatalogSource for VercelSource {
    type Snapshot = VercelSnapshot;

    fn cache_prefix(&self) -> &'static str {
        CACHE_PREFIX
    }

    fn live_source(&self) -> &'static str {
        "vercel_api"
    }

    fn label(&self) -> &'static str {
        "Vercel AI Gateway"
    }

    fn resolve_base_url(&self, profile: &ProviderProfile) -> Result<String> {
        base_url(profile)
    }

    fn models_from_snapshot(&self, snapshot: &Self::Snapshot) -> Vec<ModelInfo> {
        snapshot.models.clone()
    }

    async fn fetch_snapshot(
        &self,
        client: &reqwest::Client,
        base: &str,
        _previous: Option<&Self::Snapshot>,
    ) -> Result<Self::Snapshot> {
        let response = client
            .get(format!("{base}/models"))
            .send()
            .await
            .map_err(|error| {
                AppError::Provider(format!(
                    "Unable to reach the Vercel AI Gateway model catalog: {error}"
                ))
            })?;
        if !response.status().is_success() {
            return Err(AppError::Provider(format!(
                "Vercel AI Gateway catalog returned HTTP {}",
                response.status()
            )));
        }
        let catalog: RemoteCatalog = response.json().await.map_err(|error| {
            AppError::Provider(format!(
                "Invalid Vercel AI Gateway model catalog response: {error}"
            ))
        })?;
        let models: Vec<ModelInfo> = catalog
            .data
            .into_iter()
            .filter_map(RemoteModel::into_model)
            .collect();
        if models.is_empty() {
            return Err(AppError::Provider(
                "Vercel AI Gateway catalog listed no language models".into(),
            ));
        }
        Ok(VercelSnapshot {
            base_url: base.to_owned(),
            synced_at: chrono::Utc::now().timestamp(),
            models,
        })
    }
}
