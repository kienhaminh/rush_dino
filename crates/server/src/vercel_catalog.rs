//! Vercel AI Gateway model catalog: the gateway's `GET {base}/models`, cached per base URL so
//! an outage keeps the last good list.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use rushdino_common::{config::ProviderProfile, AppError, Result};
use rushdino_providers::{types::ModelInfo, VERCEL_BASE_URL};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Mutex;

const REFRESH_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
const RETRY_EVERY: Duration = Duration::from_secs(5 * 60);

#[derive(Serialize, Deserialize)]
struct Snapshot {
    base_url: String,
    synced_at: i64,
    models: Vec<ModelInfo>,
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

#[derive(Default)]
struct SyncStatus {
    attempted_at: Option<Instant>,
    failed: bool,
}

pub(crate) struct CatalogResult {
    pub models: Vec<ModelInfo>,
    pub source: &'static str,
}

pub(crate) struct VercelCatalog {
    data_dir: PathBuf,
    client: reqwest::Client,
    endpoints: Mutex<HashMap<String, Arc<Mutex<SyncStatus>>>>,
}

pub(crate) fn base_url(profile: &ProviderProfile) -> Result<String> {
    let raw = profile
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(VERCEL_BASE_URL)
        .trim_end_matches('/');
    let url = url::Url::parse(raw)
        .map_err(|_| AppError::Validation("Invalid Vercel AI Gateway base URL".into()))?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(AppError::Validation(
            "Vercel AI Gateway base URL must be an HTTP URL without credentials, query or fragment"
                .into(),
        ));
    }
    Ok(raw.to_owned())
}

fn cache_path(data_dir: &Path, base: &str) -> PathBuf {
    data_dir.join("model-catalogs").join(format!(
        "vercel-{}.json",
        rushdino_common::digest::sha256_hex(base)
    ))
}

fn read_snapshot(data_dir: &Path, base: &str) -> Option<Snapshot> {
    let bytes = std::fs::read(cache_path(data_dir, base)).ok()?;
    let snapshot: Snapshot = serde_json::from_slice(&bytes).ok()?;
    (snapshot.base_url == base && !snapshot.models.is_empty()).then_some(snapshot)
}

pub(crate) fn cached_models(data_dir: &Path, profile: &ProviderProfile) -> Vec<ModelInfo> {
    base_url(profile)
        .ok()
        .and_then(|base| read_snapshot(data_dir, &base))
        .map(|snapshot| snapshot.models)
        .unwrap_or_default()
}

impl VercelCatalog {
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(15))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("catalog HTTP client"),
            endpoints: Mutex::new(HashMap::new()),
        }
    }

    /// The cached list while it is fresh; otherwise a fetch, falling back to the cache.
    pub async fn models(&self, profile: &ProviderProfile, force: bool) -> Result<CatalogResult> {
        let base = base_url(profile)?;
        let endpoint = self
            .endpoints
            .lock()
            .await
            .entry(base.clone())
            .or_default()
            .clone();
        let mut status = endpoint.lock().await;
        let cached = read_snapshot(&self.data_dir, &base);
        let fresh = cached.as_ref().is_some_and(|snapshot| {
            let age = chrono::Utc::now()
                .timestamp()
                .saturating_sub(snapshot.synced_at);
            age >= 0 && age < REFRESH_EVERY.as_secs() as i64
        });
        let retry_pending = status
            .attempted_at
            .is_some_and(|last| last.elapsed() < RETRY_EVERY);
        if !force && ((fresh && !status.failed) || (retry_pending && status.failed)) {
            if let Some(snapshot) = cached {
                return Ok(CatalogResult {
                    models: snapshot.models,
                    source: if status.failed || status.attempted_at.is_none() {
                        "cached_catalog"
                    } else {
                        "vercel_api"
                    },
                });
            }
            return Err(AppError::Provider(
                "Vercel AI Gateway catalog unavailable; sync will retry automatically".into(),
            ));
        }
        status.attempted_at = Some(Instant::now());
        let fallback = |error: AppError, cached: Option<Snapshot>| {
            tracing::warn!(%error, profile_id = %profile.id, "Vercel AI Gateway catalog sync failed");
            cached
                .map(|snapshot| CatalogResult {
                    models: snapshot.models,
                    source: "cached_catalog",
                })
                .ok_or(error)
        };
        let models = match self.fetch(&base).await {
            Ok(models) => models,
            Err(error) => {
                status.failed = true;
                return fallback(error, cached);
            }
        };
        let snapshot = Snapshot {
            base_url: base.clone(),
            synced_at: chrono::Utc::now().timestamp(),
            models,
        };
        if let Err(error) = persist(&cache_path(&self.data_dir, &base), &snapshot).await {
            status.failed = true;
            return fallback(
                AppError::Provider(format!("Unable to save Vercel AI Gateway catalog: {error}")),
                cached,
            );
        }
        status.failed = false;
        Ok(CatalogResult {
            models: snapshot.models,
            source: "vercel_api",
        })
    }

    async fn fetch(&self, base: &str) -> Result<Vec<ModelInfo>> {
        let response = self
            .client
            .get(format!("{base}/models"))
            .send()
            .await
            .map_err(|_| {
                AppError::Provider("Unable to reach the Vercel AI Gateway model catalog".into())
            })?;
        if !response.status().is_success() {
            return Err(AppError::Provider(format!(
                "Vercel AI Gateway catalog returned HTTP {}",
                response.status()
            )));
        }
        let catalog: RemoteCatalog = response.json().await.map_err(|_| {
            AppError::Provider("Invalid Vercel AI Gateway model catalog response".into())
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
        Ok(models)
    }
}

async fn persist(path: &Path, snapshot: &Snapshot) -> std::io::Result<()> {
    tokio::fs::create_dir_all(path.parent().expect("catalog directory")).await?;
    let temporary = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    tokio::fs::write(
        &temporary,
        serde_json::to_vec(snapshot).map_err(std::io::Error::other)?,
    )
    .await?;
    if let Err(error) = tokio::fs::rename(&temporary, path).await {
        let _ = tokio::fs::remove_file(&temporary).await;
        return Err(error);
    }
    Ok(())
}
