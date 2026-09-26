//! Model price table shared by span cost accounting and usage estimates.
//!
//! Single source of truth: `crates/common/data/provider-model-prices.json`
//! (USD per 1M tokens). Unknown models cost zero rather than a guess.
use std::{collections::BTreeMap, sync::OnceLock};

use serde::Deserialize;

use crate::error::Result;

#[derive(Debug, Deserialize)]
struct PricingDocument {
    providers: BTreeMap<String, BTreeMap<String, ModelPrice>>,
}

#[derive(Debug, Deserialize)]
struct ModelPrice {
    input: f64,
    output: f64,
    #[serde(rename = "cacheRead")]
    cache_read: Option<f64>,
    #[serde(rename = "cacheWrite")]
    cache_write: Option<f64>,
}

fn pricing_document() -> &'static PricingDocument {
    static PRICING: OnceLock<PricingDocument> = OnceLock::new();
    PRICING.get_or_init(|| {
        serde_json::from_str(include_str!("../data/provider-model-prices.json"))
            .expect("provider-model-prices.json must remain valid")
    })
}

fn lookup(provider: &str, model: &str) -> Option<&'static ModelPrice> {
    let document = pricing_document();
    let key = provider.to_ascii_lowercase().replace('-', "_");
    if let Some(price) = document
        .providers
        .get(&key)
        .or_else(|| document.providers.get(&provider.to_ascii_lowercase()))
        .and_then(|models| models.get(model))
    {
        return Some(price);
    }
    document
        .providers
        .values()
        .find_map(|models| models.get(model))
}

pub fn is_priced(provider: &str, model: &str) -> bool {
    lookup(provider, model).is_some()
}

/// Cost of one usage record in micro-USD, or zero for unknown models.
pub fn estimate_cost_micro_usd(
    provider: &str,
    model: &str,
    prompt_tokens: i64,
    completion_tokens: i64,
    cache_read_tokens: i64,
    cache_write_tokens: i64,
) -> i64 {
    let Some(rates) = lookup(provider, model) else {
        return 0;
    };
    let fresh_input = prompt_tokens.saturating_sub(cache_read_tokens).max(0) as f64;
    let cache_read_rate = rates.cache_read.unwrap_or(rates.input);
    let cache_write_rate = rates.cache_write.unwrap_or(0.0);
    let cost_usd = fresh_input * rates.input / 1_000_000.0
        + cache_read_tokens as f64 * cache_read_rate / 1_000_000.0
        + completion_tokens as f64 * rates.output / 1_000_000.0
        + cache_write_tokens as f64 * cache_write_rate / 1_000_000.0;
    (cost_usd * 1_000_000.0).round() as i64
}

/// Input/output cost in dollars, ignoring cache tiers. Used for turn estimates.
pub fn estimate_cost_usd(
    provider: &str,
    model: &str,
    prompt_tokens: i64,
    completion_tokens: i64,
) -> (f64, f64) {
    let Some(rates) = lookup(provider, model) else {
        return (0.0, 0.0);
    };
    (
        prompt_tokens as f64 * rates.input / 1_000_000.0,
        completion_tokens as f64 * rates.output / 1_000_000.0,
    )
}

/// Human-readable validation for startup checks and tests.
pub fn validate_table() -> Result<()> {
    let _ = pricing_document();
    Ok(())
}
