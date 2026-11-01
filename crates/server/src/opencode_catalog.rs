//! Live OpenCode model catalog: the plan's `/v1/models` list says what is served now, and
//! models.dev says which wire API each model speaks and what it costs. The merged list is
//! cached under `model-catalogs/`; without one the bundled snapshot is used.
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use rushdino_common::{
    config::{Provider, ProviderProfile},
    AppError, Result,
};
use rushdino_providers::{
    opencode::{self, OpenCodeApi, OpenCodePlan},
    types::ModelInfo,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Mutex;

use crate::{openrouter_catalog::CatalogResult, AppState};

const REFRESH_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
const RETRY_EVERY: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    #[serde(flatten)]
    model: ModelInfo,
    api: OpenCodeApi,
}

#[derive(Serialize, Deserialize)]
struct Snapshot {
    base_url: String,
    synced_at: i64,
    models: Vec<Entry>,
}

#[derive(Default)]
struct SyncStatus {
    attempted_at: Option<Instant>,
    failed: bool,
}

pub(crate) struct OpenCodeCatalog {
    data_dir: PathBuf,
    metadata_url: String,
    client: reqwest::Client,
    endpoints: Mutex<HashMap<String, Arc<Mutex<SyncStatus>>>>,
}

fn cache_path(data_dir: &Path, base: &str) -> PathBuf {
    data_dir.join("model-catalogs").join(format!(
        "opencode-{}.json",
        rushdino_common::digest::sha256_hex(base)
    ))
}

fn read_snapshot(data_dir: &Path, base: &str) -> Option<Snapshot> {
    let bytes = std::fs::read(cache_path(data_dir, base)).ok()?;
    let snapshot: Snapshot = serde_json::from_slice(&bytes).ok()?;
    (snapshot.base_url == base && !snapshot.models.is_empty()).then_some(snapshot)
}

fn cached_entries(data_dir: &Path, profile: &ProviderProfile) -> Option<Vec<Entry>> {
    let (base, _) = opencode::resolve_base_url(profile.base_url.as_deref()).ok()?;
    read_snapshot(data_dir, &base).map(|snapshot| snapshot.models)
}

/// The last synced list, or the bundled snapshot before the first sync.
pub(crate) fn cached_models(data_dir: &Path, profile: &ProviderProfile) -> Vec<ModelInfo> {
    cached_entries(data_dir, profile)
        .map(|entries| entries.into_iter().map(|entry| entry.model).collect())
        .unwrap_or_else(|| opencode::catalog(profile.base_url.as_deref()))
}

/// Model → wire API from the last sync; empty means the bundled snapshot decides.
pub(crate) fn cached_routes(
    data_dir: &Path,
    profile: &ProviderProfile,
) -> BTreeMap<String, OpenCodeApi> {
    cached_entries(data_dir, profile)
        .unwrap_or_default()
        .into_iter()
        .map(|entry| (entry.model.id, entry.api))
        .collect()
}

/// Keeps every OpenCode profile's list current while the server runs. Each tick only fetches
/// when a cache is older than [`REFRESH_EVERY`] or a failed sync is due a retry, and reloads the
/// engine provider when a sync changed which API a model is routed to.
pub(crate) fn spawn_sync(state: AppState) {
    tokio::spawn(async move {
        let mut timer = tokio::time::interval(RETRY_EVERY);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            timer.tick().await;
            let config = state.config();
            let mut routes_changed = false;
            for profile in config
                .profiles
                .iter()
                .filter(|profile| profile.provider_kind == Provider::OpenCode)
            {
                let before = cached_routes(&config.data_dir, profile);
                if state.opencode_catalog.models(profile, false).await.is_ok() {
                    routes_changed |= cached_routes(&config.data_dir, profile) != before;
                }
            }
            if routes_changed {
                if let Err(error) = crate::refresh_engine_provider(&state).await {
                    tracing::warn!(%error, "Unable to apply the synced OpenCode routes");
                }
            }
        }
    });
}

impl OpenCodeCatalog {
    pub fn new(data_dir: PathBuf, metadata_url: String) -> Self {
        Self {
            data_dir,
            metadata_url,
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(20))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("catalog HTTP client"),
            endpoints: Mutex::new(HashMap::new()),
        }
    }

    pub async fn models(&self, profile: &ProviderProfile, force: bool) -> Result<CatalogResult> {
        let (base, plan) = opencode::resolve_base_url(profile.base_url.as_deref())?;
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
        let fallback = |cached: Option<Snapshot>| match cached {
            Some(snapshot) => CatalogResult {
                models: snapshot
                    .models
                    .into_iter()
                    .map(|entry| entry.model)
                    .collect(),
                source: "cached_catalog",
            },
            None => CatalogResult {
                models: opencode::catalog(Some(&base)),
                source: "static_catalog",
            },
        };
        if !force && ((fresh && !status.failed) || retry_pending) {
            let mut result = fallback(cached);
            if fresh && !status.failed && status.attempted_at.is_some() {
                result.source = "opencode_api";
            }
            return Ok(result);
        }
        status.attempted_at = Some(Instant::now());
        let previous = cached
            .as_ref()
            .map_or(&[][..], |snapshot| &snapshot.models[..]);
        let entries = match self.fetch(&base, plan, previous).await {
            Ok(entries) => entries,
            Err(error) => {
                status.failed = true;
                tracing::warn!(%error, profile_id = %profile.id, "OpenCode catalog sync failed");
                return Ok(fallback(cached));
            }
        };
        let snapshot = Snapshot {
            base_url: base.clone(),
            synced_at: chrono::Utc::now().timestamp(),
            models: entries,
        };
        if let Err(error) = persist(&cache_path(&self.data_dir, &base), &snapshot).await {
            status.failed = true;
            tracing::warn!(%error, "Unable to save OpenCode catalog");
            return Ok(fallback(cached));
        }
        status.failed = false;
        Ok(CatalogResult {
            models: snapshot
                .models
                .into_iter()
                .map(|entry| entry.model)
                .collect(),
            source: "opencode_api",
        })
    }

    async fn fetch(
        &self,
        base: &str,
        plan: OpenCodePlan,
        previous: &[Entry],
    ) -> Result<Vec<Entry>> {
        let live: Value = self.get_json(&format!("{base}/v1/models")).await?;
        let ids: Vec<&str> = live["data"]
            .as_array()
            .ok_or_else(|| AppError::Provider("Invalid OpenCode model list".into()))?
            .iter()
            .filter_map(|model| model["id"].as_str())
            .collect();
        // Metadata only enriches the live list; without it the last sync, then the bundled
        // snapshot, still route known ids.
        let metadata = match self.get_json(&self.metadata_url).await {
            Ok(document) => document[plan.models_dev_id()].clone(),
            Err(error) => {
                tracing::warn!(%error, "models.dev metadata unavailable; using bundled routes");
                Value::Null
            }
        };
        let entries: Vec<Entry> = ids
            .into_iter()
            .filter_map(|id| {
                let known = (!metadata["models"][id].is_object())
                    .then(|| previous.iter().find(|entry| entry.model.id == id))
                    .flatten();
                known.cloned().or_else(|| entry(plan, &metadata, id))
            })
            .collect();
        if entries.is_empty() {
            return Err(AppError::Provider(
                "OpenCode listed no models RushDino can use".into(),
            ));
        }
        Ok(entries)
    }

    async fn get_json(&self, url: &str) -> Result<Value> {
        let response = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|_| AppError::Provider(format!("Unable to reach {url}")))?;
        if !response.status().is_success() {
            return Err(AppError::Provider(format!(
                "{url} returned HTTP {}",
                response.status()
            )));
        }
        response
            .json()
            .await
            .map_err(|_| AppError::Provider(format!("Invalid JSON from {url}")))
    }
}

fn entry(plan: OpenCodePlan, provider: &Value, id: &str) -> Option<Entry> {
    let meta = &provider["models"][id];
    let npm = meta["provider"]["npm"]
        .as_str()
        .or_else(|| provider["npm"].as_str());
    let api = if meta.is_object() {
        npm.and_then(OpenCodeApi::from_npm)?
    } else {
        plan.bundled_api(id)?
    };
    let cost = &meta["cost"];
    let is_free = match (cost["input"].as_f64(), cost["output"].as_f64()) {
        (Some(input), Some(output)) => input == 0.0 && output == 0.0,
        _ => id.ends_with("-free"),
    };
    Some(Entry {
        model: ModelInfo {
            id: id.to_owned(),
            name: meta["name"].as_str().map(str::to_owned),
            description: None,
            context_window: meta["limit"]["context"]
                .as_u64()
                .and_then(|value| u32::try_from(value).ok()),
            is_reasoning: meta["reasoning"].as_bool(),
            openrouter: None,
            is_free: Some(is_free),
            released_at: None,
        },
        api,
    })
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
