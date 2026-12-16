//! Live OpenCode model catalog: the plan's `/v1/models` list says what is served now, and
//! models.dev says which wire API each model speaks and what it costs. The merged list is
//! cached under `model-catalogs/`; without one the bundled snapshot is used.
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};

use async_trait::async_trait;
use rushdino_common::{
    config::ProviderProfile,
    pricing::{register_provider_prices, ModelPrice},
    AppError, Result,
};
use rushdino_providers::{
    opencode::{self, OpenCodeApi, OpenCodePlan},
    types::ModelInfo,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::gateway_catalog::{
    cache_path, CachedCatalog, CatalogResult, CatalogSource, DiskCatalogCache, SnapshotMeta,
};

const CACHE_PREFIX: &str = "opencode";

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Entry {
    #[serde(flatten)]
    model: ModelInfo,
    api: OpenCodeApi,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    price: Option<ModelPrice>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct OpenCodeSnapshot {
    base_url: String,
    synced_at: i64,
    models: Vec<Entry>,
}

impl SnapshotMeta for OpenCodeSnapshot {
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

pub(crate) struct OpenCodeSource {
    metadata_url: String,
}

pub(crate) type OpenCodeCatalog = CachedCatalog<OpenCodeSource>;

pub(crate) fn catalog(data_dir: PathBuf, metadata_url: String) -> OpenCodeCatalog {
    CachedCatalog::new(
        OpenCodeSource { metadata_url },
        data_dir,
        Duration::from_secs(20),
    )
}

#[derive(Clone)]
struct CachedOpenCodeSnapshot {
    models: Vec<ModelInfo>,
    routes: BTreeMap<String, OpenCodeApi>,
}

fn opencode_disk_cache() -> &'static DiskCatalogCache<Arc<CachedOpenCodeSnapshot>> {
    static CACHE: OnceLock<DiskCatalogCache<Arc<CachedOpenCodeSnapshot>>> = OnceLock::new();
    CACHE.get_or_init(DiskCatalogCache::default)
}

fn normalize_entry_model(plan: OpenCodePlan, entry: &Entry) -> ModelInfo {
    let mut model = entry.model.clone();
    if model.is_free.is_none() {
        let free = entry
            .price
            .map(|p| p.input == 0.0 && p.output == 0.0)
            .unwrap_or_else(|| opencode::infer_is_free(plan, &model.id));
        model.is_free = Some(free);
    }
    model
}

fn cached_snapshot(
    data_dir: &Path,
    profile: &ProviderProfile,
) -> Option<Arc<CachedOpenCodeSnapshot>> {
    let (base, plan) = opencode::resolve_base_url(profile.base_url.as_deref()).ok()?;
    let path = cache_path(data_dir, CACHE_PREFIX, &base);
    opencode_disk_cache().get_or_load(&path, |bytes| {
        let snapshot: OpenCodeSnapshot = serde_json::from_slice(bytes).ok()?;
        if snapshot.base_url() != base || snapshot.is_empty() {
            return None;
        }
        let mut models = Vec::with_capacity(snapshot.models.len());
        let mut routes = BTreeMap::new();
        for entry in snapshot.models {
            routes.insert(entry.model.id.clone(), entry.api);
            models.push(normalize_entry_model(plan, &entry));
        }
        Some(Arc::new(CachedOpenCodeSnapshot { models, routes }))
    })
}

/// The last synced list, or the bundled snapshot before the first sync.
pub(crate) fn cached_models(data_dir: &Path, profile: &ProviderProfile) -> Vec<ModelInfo> {
    cached_snapshot(data_dir, profile)
        .map(|snapshot| snapshot.models.clone())
        .unwrap_or_else(|| opencode::catalog(profile.base_url.as_deref()))
}

/// Model → wire API from the last sync; empty means the bundled snapshot decides.
pub(crate) fn cached_routes(
    data_dir: &Path,
    profile: &ProviderProfile,
) -> BTreeMap<String, OpenCodeApi> {
    cached_snapshot(data_dir, profile)
        .map(|snapshot| snapshot.routes.clone())
        .unwrap_or_default()
}

/// Seeds live OpenCode prices from any cached snapshots already on disk.
pub(crate) fn seed_cached_prices(data_dir: &Path) {
    let Ok(entries) = std::fs::read_dir(data_dir.join("model-catalogs")) else {
        return;
    };
    let mut prices = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        if !name
            .to_string_lossy()
            .starts_with(&format!("{CACHE_PREFIX}-"))
        {
            continue;
        }
        let Ok(bytes) = std::fs::read(entry.path()) else {
            continue;
        };
        let Ok(snapshot) = serde_json::from_slice::<OpenCodeSnapshot>(&bytes) else {
            continue;
        };
        for item in snapshot.models {
            if let Some(price) = item.price {
                prices.push((item.model.id, price));
            }
        }
    }
    if !prices.is_empty() {
        register_provider_prices("opencode", prices);
    }
}

fn register_snapshot_prices(models: &[Entry]) {
    let prices: Vec<(String, ModelPrice)> = models
        .iter()
        .filter_map(|entry| entry.price.map(|price| (entry.model.id.clone(), price)))
        .collect();
    if !prices.is_empty() {
        register_provider_prices("opencode", prices);
    }
}

#[async_trait]
impl CatalogSource for OpenCodeSource {
    type Snapshot = OpenCodeSnapshot;

    fn cache_prefix(&self) -> &'static str {
        CACHE_PREFIX
    }

    fn live_source(&self) -> &'static str {
        "opencode_api"
    }

    fn label(&self) -> &'static str {
        "OpenCode"
    }

    fn resolve_base_url(&self, profile: &ProviderProfile) -> Result<String> {
        opencode::resolve_base_url(profile.base_url.as_deref()).map(|(base, _)| base)
    }

    fn models_from_snapshot(&self, snapshot: &Self::Snapshot) -> Vec<ModelInfo> {
        register_snapshot_prices(&snapshot.models);
        let plan = opencode::resolve_base_url(Some(&snapshot.base_url))
            .map_or(OpenCodePlan::Zen, |(_, plan)| plan);
        snapshot
            .models
            .iter()
            .map(|entry| normalize_entry_model(plan, entry))
            .collect()
    }

    fn empty_fallback(&self, base: &str) -> Option<CatalogResult> {
        Some(CatalogResult {
            models: opencode::catalog(Some(base)),
            source: "static_catalog",
        })
    }

    async fn fetch_snapshot(
        &self,
        client: &reqwest::Client,
        base: &str,
        previous: Option<&Self::Snapshot>,
    ) -> Result<Self::Snapshot> {
        let (_, plan) = opencode::resolve_base_url(Some(base))?;
        let previous = previous.map_or(&[][..], |snapshot| &snapshot.models[..]);
        let live = get_json(client, &format!("{base}/v1/models")).await?;
        let ids: Vec<&str> = live["data"]
            .as_array()
            .ok_or_else(|| AppError::Provider("Invalid OpenCode model list".into()))?
            .iter()
            .filter_map(|model| model["id"].as_str())
            .collect();
        // Metadata only enriches the live list; without it the last sync, then the bundled
        // snapshot, still route known ids.
        let metadata = match get_json(client, &self.metadata_url).await {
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
        Ok(OpenCodeSnapshot {
            base_url: base.to_owned(),
            synced_at: chrono::Utc::now().timestamp(),
            models: entries,
        })
    }
}

async fn get_json(client: &reqwest::Client, url: &str) -> Result<Value> {
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|error| AppError::Provider(format!("Unable to reach {url}: {error}")))?;
    if !response.status().is_success() {
        return Err(AppError::Provider(format!(
            "{url} returned HTTP {}",
            response.status()
        )));
    }
    response
        .json()
        .await
        .map_err(|error| AppError::Provider(format!("Invalid JSON from {url}: {error}")))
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
    let parse_rate = |v: &Value| v.as_f64().filter(|n| n.is_finite() && *n >= 0.0);
    let price = match (parse_rate(&cost["input"]), parse_rate(&cost["output"])) {
        (Some(input), Some(output)) => Some(ModelPrice {
            input,
            output,
            cache_read: parse_rate(&cost["cache_read"]).or_else(|| parse_rate(&cost["cacheRead"])),
            cache_write: parse_rate(&cost["cache_write"])
                .or_else(|| parse_rate(&cost["cacheWrite"])),
        }),
        _ => None,
    };
    let is_free = price
        .map(|p| p.input == 0.0 && p.output == 0.0)
        .unwrap_or_else(|| opencode::infer_is_free(plan, id));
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
        price,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn opencode_entry_parses_live_cost_and_registers_pricing() {
        let provider = json!({
            "npm": "@ai-sdk/openai",
            "models": {
                "opencode-test-paid": {
                    "name": "Paid Model",
                    "cost": {
                        "input": 3.0,
                        "output": 15.0,
                        "cache_read": 0.3,
                        "cache_write": 3.75
                    }
                }
            }
        });
        let item = entry(OpenCodePlan::Zen, &provider, "opencode-test-paid").expect("entry");
        assert_eq!(item.model.is_free, Some(false));
        let price = item.price.expect("price");
        assert_eq!(price.input, 3.0);
        assert_eq!(price.output, 15.0);
        register_snapshot_prices(&[item]);
        let micro = rushdino_common::pricing::estimate_cost_micro_usd(
            "opencode",
            "opencode-test-paid",
            1_000_000,
            100_000,
            0,
            0,
        );
        assert_eq!(micro, 4_500_000);
    }

    #[test]
    fn entry_and_legacy_snapshot_infer_free_models_without_live_metadata() {
        let bundled_free = entry(OpenCodePlan::Zen, &Value::Null, "big-pickle").expect("entry");
        assert_eq!(bundled_free.model.is_free, Some(true));

        let legacy_snapshot = OpenCodeSnapshot {
            base_url: opencode::DEFAULT_BASE_URL.to_owned(),
            synced_at: 0,
            models: vec![Entry {
                model: ModelInfo {
                    id: "big-pickle".to_owned(),
                    name: Some("Big Pickle".to_owned()),
                    description: None,
                    context_window: None,
                    is_reasoning: Some(true),
                    openrouter: None,
                    is_free: None,
                    released_at: None,
                },
                api: OpenCodeApi::ChatCompletions,
                price: None,
            }],
        };
        let source = OpenCodeSource {
            metadata_url: String::new(),
        };
        let models = source.models_from_snapshot(&legacy_snapshot);
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].is_free, Some(true));
    }
}
