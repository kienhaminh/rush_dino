use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use rushdino_common::{
    config::{Provider, ProviderProfile},
    AppConfig, AppError, Result,
};
use rushdino_providers::types::ModelInfo;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

#[path = "openrouter_discovery.rs"]
mod discovery;
use discovery::RemoteCatalog;

const REFRESH_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
const RETRY_EVERY: Duration = Duration::from_secs(5 * 60);
const DEFAULT_BASE_URL: &str = "https://openrouter.ai/api/v1";

#[derive(Serialize, Deserialize)]
struct Snapshot {
    base_url: String,
    synced_at: i64,
    models: Vec<ModelInfo>,
    #[serde(default)]
    discovery_initialized: bool,
    #[serde(default)]
    free_history: HashMap<String, i64>,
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

pub(crate) struct OpenRouterCatalog {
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
        .unwrap_or(DEFAULT_BASE_URL)
        .trim_end_matches('/');
    let url = url::Url::parse(raw)
        .map_err(|_| AppError::Validation("Invalid OpenRouter base URL".into()))?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(AppError::Validation(
            "OpenRouter base URL must be an HTTP URL without credentials, query or fragment".into(),
        ));
    }
    Ok(raw.to_owned())
}

fn cache_path(data_dir: &Path, base: &str) -> PathBuf {
    data_dir.join("model-catalogs").join(format!(
        "openrouter-{:x}.json",
        Sha256::digest(base.as_bytes())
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

impl OpenRouterCatalog {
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
            snapshot.discovery_initialized && age >= 0 && age < REFRESH_EVERY.as_secs() as i64
        });
        let retry_pending = status
            .attempted_at
            .is_some_and(|last| last.elapsed() < RETRY_EVERY);
        if !force && ((fresh && !status.failed) || retry_pending) {
            if let Some(snapshot) = cached {
                return Ok(CatalogResult {
                    models: snapshot.models,
                    source: if status.failed || status.attempted_at.is_none() {
                        "cached_catalog"
                    } else {
                        "openrouter_api"
                    },
                });
            }
            return Err(AppError::Provider(
                "OpenRouter catalog unavailable; sync will retry automatically".into(),
            ));
        }
        status.attempted_at = Some(Instant::now());
        match self.fetch(&base).await {
            Ok(mut models) => {
                let now = chrono::Utc::now().timestamp();
                let mut history = cached
                    .as_ref()
                    .map(|snapshot| snapshot.free_history.clone())
                    .unwrap_or_default();
                discovery::annotate(
                    &mut models,
                    &mut history,
                    cached
                        .as_ref()
                        .is_some_and(|snapshot| snapshot.discovery_initialized),
                    now,
                );
                let snapshot = Snapshot {
                    base_url: base.clone(),
                    synced_at: now,
                    models: models.clone(),
                    discovery_initialized: true,
                    free_history: history,
                };
                let path = cache_path(&self.data_dir, &base);
                let persist = async {
                    tokio::fs::create_dir_all(path.parent().expect("catalog directory")).await?;
                    let temporary = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
                    tokio::fs::write(
                        &temporary,
                        serde_json::to_vec(&snapshot).map_err(std::io::Error::other)?,
                    )
                    .await?;
                    if let Err(error) = tokio::fs::rename(&temporary, &path).await {
                        let _ = tokio::fs::remove_file(&temporary).await;
                        return Err(error);
                    }
                    Ok::<_, std::io::Error>(())
                }
                .await;
                if let Err(error) = persist {
                    status.failed = true;
                    tracing::warn!(%error, "Unable to save OpenRouter catalog");
                    return cached
                        .map(|snapshot| CatalogResult {
                            models: snapshot.models,
                            source: "cached_catalog",
                        })
                        .ok_or_else(|| {
                            AppError::Provider(format!(
                                "Unable to save OpenRouter catalog: {error}"
                            ))
                        });
                }
                status.failed = false;
                Ok(CatalogResult {
                    models,
                    source: "openrouter_api",
                })
            }
            Err(error) => {
                status.failed = true;
                tracing::warn!(%error, profile_id = %profile.id, "OpenRouter catalog sync failed");
                if let Some(snapshot) = cached {
                    Ok(CatalogResult {
                        models: snapshot.models,
                        source: "cached_catalog",
                    })
                } else {
                    Err(error)
                }
            }
        }
    }

    async fn fetch(&self, base: &str) -> Result<Vec<ModelInfo>> {
        let response = self
            .client
            .get(format!("{base}/models"))
            .send()
            .await
            .map_err(|_| AppError::Provider("Unable to reach OpenRouter model catalog".into()))?;
        if !response.status().is_success() {
            return Err(AppError::Provider(format!(
                "OpenRouter catalog returned HTTP {}",
                response.status()
            )));
        }
        let catalog: RemoteCatalog = response
            .json()
            .await
            .map_err(|_| AppError::Provider("Invalid OpenRouter model catalog response".into()))?;
        catalog.into_models()
    }
}

pub(crate) fn spawn_sync(catalog: &Arc<OpenRouterCatalog>, config_path: PathBuf) {
    let catalog = Arc::downgrade(catalog);
    tokio::spawn(async move {
        let mut timer = tokio::time::interval(RETRY_EVERY);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            timer.tick().await;
            let Some(catalog) = catalog.upgrade() else {
                break;
            };
            let config = match AppConfig::load_from_path(&config_path) {
                Ok(config) => config,
                Err(error) => {
                    tracing::warn!(%error, "Unable to load config for model catalog sync");
                    continue;
                }
            };
            for profile in config
                .profiles
                .iter()
                .filter(|profile| profile.provider_kind == Provider::OpenRouter)
            {
                let _ = catalog.models(profile, false).await;
            }
        }
    });
}
