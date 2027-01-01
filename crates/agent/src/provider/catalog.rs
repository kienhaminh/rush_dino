//! Model catalog, live `/models` discovery, and thread-safe TTL [`ModelRegistry`] cache.
use std::{
    collections::HashMap,
    sync::RwLock,
    time::{Duration, Instant},
};

use chrono::DateTime;
use reqwest::Client;
use rushdino_common::{AppError, Result, config::Provider as ProviderKind};
use serde_json::Value;

use crate::{
    constants::{
        ANTHROPIC_API_VERSION, ANTHROPIC_DEFAULT_BASE_URL, OPENROUTER_BASE_URL, VERCEL_BASE_URL,
    },
    provider::types::ModelInfo,
};

pub use crate::constants::{DEFAULT_ANTHROPIC_MODEL, DEFAULT_MAIN_MODEL};

/// Static curated model list for providers with fixed subscription catalogs or offline fallback.
pub fn static_models(kind: ProviderKind) -> Vec<ModelInfo> {
    match kind {
        ProviderKind::OpenAI => vec![
            model_entry(
                DEFAULT_MAIN_MODEL,
                "GPT-6.3 Astra",
                "Flagship for complex coding, design and research",
                1_050_000,
            ),
            model_entry(
                "gpt-6.2-astra",
                "GPT-6.2 Astra",
                "Earlier Astra for complex reasoning and coding",
                1_050_000,
            ),
            model_entry(
                "gpt-6.2-sol",
                "GPT-6.2 Sol",
                "Everyday reasoning, coding and agentic work",
                1_050_000,
            ),
        ],
        ProviderKind::Anthropic => vec![model_entry(
            DEFAULT_ANTHROPIC_MODEL,
            "Claude Opus 5.5",
            "Long-running agentic coding and knowledge work",
            1_000_000,
        )],
        _ => Vec::new(),
    }
}

/// Parses an OpenAI/OpenRouter/Vercel `/models` JSON payload (`{ "data": [...] }`).
pub fn parse_openai(body: &Value) -> Vec<ModelInfo> {
    let Some(items) = body.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut models: Vec<ModelInfo> = items
        .iter()
        .filter_map(|item| {
            let id = item.get("id")?.as_str()?.trim();
            if id.is_empty() {
                return None;
            }
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let description = item
                .get("description")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let context_window = item
                .get("context_length")
                .or_else(|| item.get("context_window"))
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok());
            let is_free = item
                .get("pricing")
                .and_then(|p| p.get("prompt"))
                .and_then(Value::as_str)
                .map(|price| price == "0" || price == "0.0")
                .or_else(|| id.ends_with(":free").then_some(true));
            let released_at = item.get("created").and_then(Value::as_i64);
            let supports_reasoning = item
                .get("supported_parameters")
                .and_then(Value::as_array)
                .is_some_and(|params| {
                    params
                        .iter()
                        .any(|p| matches!(p.as_str(), Some("reasoning" | "include_reasoning")))
                });
            let (is_reasoning, reasoning_efforts) = if supports_reasoning {
                (Some(true), Some(standard_efforts()))
            } else {
                (None, None)
            };

            Some(ModelInfo {
                id: id.to_owned(),
                name,
                description,
                context_window,
                is_reasoning,
                reasoning_efforts,
                is_free,
                released_at,
            })
        })
        .collect();
    models.sort_by(|a, b| a.id.cmp(&b.id));
    models
}

/// Parses an Anthropic `GET /v1/models` JSON payload (`{ "data": [...] }`).
pub fn parse_anthropic(body: &Value) -> Vec<ModelInfo> {
    let Some(items) = body.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut models: Vec<ModelInfo> = items
        .iter()
        .filter_map(|item| {
            let id = item.get("id")?.as_str()?.trim();
            if id.is_empty() {
                return None;
            }
            let name = item
                .get("display_name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let released_at = item
                .get("created_at")
                .and_then(Value::as_str)
                .and_then(|raw| DateTime::parse_from_rfc3339(raw).ok())
                .map(|dt| dt.timestamp());

            Some(ModelInfo {
                id: id.to_owned(),
                name,
                description: None,
                context_window: None,
                is_reasoning: Some(true),
                reasoning_efforts: Some(standard_efforts()),
                is_free: None,
                released_at,
            })
        })
        .collect();
    models.sort_by(|a, b| a.id.cmp(&b.id));
    models
}

/// Fetches the live `/models` list from an OpenAI-compatible gateway (OpenRouter, Vercel, etc.).
pub(crate) async fn fetch_openai(
    client: &Client,
    base_url: &str,
    api_key: Option<&str>,
) -> Result<Vec<ModelInfo>> {
    let url = format!("{}/models", base_url.trim_end_matches('/'));
    let mut req = client.get(&url);
    if let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) {
        req = req.bearer_auth(key);
    }
    let response = req
        .send()
        .await
        .map_err(|e| AppError::Provider(format!("failed to fetch models from {url}: {e}")))?;
    if !response.status().is_success() {
        return Err(AppError::Provider(format!(
            "model list request to {url} failed with HTTP {}",
            response.status().as_u16()
        )));
    }
    let body: Value = response
        .json()
        .await
        .map_err(|e| AppError::Provider(format!("invalid model list JSON from {url}: {e}")))?;
    Ok(parse_openai(&body))
}

/// Fetches the live model list from Anthropic's `/v1/models` endpoint using API key or OAuth token.
async fn fetch_anthropic(
    client: &Client,
    base_url: Option<&str>,
    api_key: Option<&str>,
    oauth_token: Option<&str>,
) -> Result<Vec<ModelInfo>> {
    let base = base_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(ANTHROPIC_DEFAULT_BASE_URL)
        .trim_end_matches('/');
    let url = if base.ends_with("/v1") {
        format!("{base}/models")
    } else {
        format!("{base}/v1/models")
    };
    let mut req = client
        .get(&url)
        .header("anthropic-version", ANTHROPIC_API_VERSION);
    if let Some(token) = oauth_token.map(str::trim).filter(|s| !s.is_empty()) {
        req = req.bearer_auth(token);
    } else if let Some(key) = api_key.map(str::trim).filter(|s| !s.is_empty()) {
        req = req.header("x-api-key", key);
    } else {
        return Err(AppError::Provider(
            "missing credentials for Anthropic model catalog".into(),
        ));
    }

    let response = req
        .send()
        .await
        .map_err(|e| AppError::Provider(format!("failed to fetch models from {url}: {e}")))?;
    if !response.status().is_success() {
        return Err(AppError::Provider(format!(
            "Anthropic model list request failed with HTTP {}",
            response.status().as_u16()
        )));
    }
    let body: Value = response
        .json()
        .await
        .map_err(|e| AppError::Provider(format!("invalid Anthropic model list JSON: {e}")))?;
    Ok(parse_anthropic(&body))
}

/// Fetches live models for `kind` using its configured gateway URL and credentials.
pub async fn fetch_models(
    client: &Client,
    kind: &ProviderKind,
    base_url: Option<&str>,
    api_key: Option<&str>,
    oauth_token: Option<&str>,
) -> Result<Vec<ModelInfo>> {
    let custom_base = base_url.map(str::trim).filter(|s| !s.is_empty());
    match kind {
        ProviderKind::OpenRouter => {
            fetch_openai(client, custom_base.unwrap_or(OPENROUTER_BASE_URL), api_key).await
        }
        ProviderKind::Vercel => {
            fetch_openai(client, custom_base.unwrap_or(VERCEL_BASE_URL), api_key).await
        }
        ProviderKind::Anthropic => fetch_anthropic(client, custom_base, api_key, oauth_token).await,
        ProviderKind::OpenAI => {
            if let Some(url) = custom_base {
                fetch_openai(client, url, oauth_token.or(api_key)).await
            } else {
                Ok(static_models(ProviderKind::OpenAI))
            }
        }
        ProviderKind::OpenCode | ProviderKind::Antigravity => Ok(Vec::new()),
    }
}

struct CachedCatalog {
    models: Vec<ModelInfo>,
    fetched_at: Instant,
}

/// In-memory TTL registry managing discovered and static models per profile ID.
#[derive(Default)]
pub struct ModelRegistry {
    by_profile: RwLock<HashMap<String, CachedCatalog>>,
}

impl ModelRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&self, profile_id: impl Into<String>, models: Vec<ModelInfo>) {
        self.by_profile
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                profile_id.into(),
                CachedCatalog {
                    models,
                    fetched_at: Instant::now(),
                },
            );
    }

    /// Returns cached models when present and younger than `ttl`.
    pub fn get_fresh(&self, profile_id: &str, ttl: Duration) -> Option<Vec<ModelInfo>> {
        if ttl.is_zero() {
            return None;
        }
        let guard = self.by_profile.read().unwrap_or_else(|e| e.into_inner());
        let entry = guard.get(profile_id)?;
        (entry.fetched_at.elapsed() < ttl).then(|| entry.models.clone())
    }

    pub fn list(&self, profile_id: &str) -> Vec<ModelInfo> {
        self.by_profile
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(profile_id)
            .map(|entry| entry.models.clone())
            .unwrap_or_default()
    }

    pub fn find(&self, profile_id: &str, model_id: &str) -> Option<ModelInfo> {
        self.by_profile
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(profile_id)?
            .models
            .iter()
            .find(|m| m.id == model_id)
            .cloned()
    }

    pub fn remove(&self, profile_id: &str) {
        self.by_profile
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(profile_id);
    }
}

fn standard_efforts() -> Vec<String> {
    vec!["low".into(), "medium".into(), "high".into()]
}

fn model_entry(id: &str, name: &str, description: &str, context_window: u32) -> ModelInfo {
    ModelInfo {
        id: id.to_owned(),
        name: Some(name.to_owned()),
        description: Some(description.to_owned()),
        context_window: Some(context_window),
        is_reasoning: Some(true),
        reasoning_efforts: Some(standard_efforts()),
        is_free: None,
        released_at: None,
    }
}
