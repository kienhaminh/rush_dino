//! Model price table shared by span cost accounting and usage estimates.
//!
//! Single source of truth: `crates/common/data/provider-model-prices.json`
//! (USD per 1M tokens). Unknown models cost zero rather than a guess.
use std::{
    collections::{BTreeMap, HashMap},
    sync::{OnceLock, RwLock},
};

use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
struct PricingDocument {
    providers: BTreeMap<String, BTreeMap<String, ModelPrice>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ModelPrice {
    pub input: f64,
    pub output: f64,
    #[serde(rename = "cacheRead", default)]
    pub cache_read: Option<f64>,
    #[serde(rename = "cacheWrite", default)]
    pub cache_write: Option<f64>,
}

fn live_prices() -> &'static RwLock<HashMap<String, HashMap<String, ModelPrice>>> {
    static LIVE: OnceLock<RwLock<HashMap<String, HashMap<String, ModelPrice>>>> = OnceLock::new();
    LIVE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn valid_rate(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}

fn valid_price(price: &ModelPrice) -> bool {
    valid_rate(price.input)
        && valid_rate(price.output)
        && price.cache_read.is_none_or(valid_rate)
        && price.cache_write.is_none_or(valid_rate)
}

/// Registers validated per-1M-token rates for `provider` (for example from a live gateway catalog).
/// Entries with empty model names or non-finite/negative rates are dropped.
pub fn register_provider_prices(
    provider: &str,
    entries: impl IntoIterator<Item = (String, ModelPrice)>,
) {
    let key = provider.to_ascii_lowercase().replace('-', "_");
    let valid: HashMap<String, ModelPrice> = entries
        .into_iter()
        .filter_map(|(model, price)| {
            let trimmed = model.trim();
            (!trimmed.is_empty() && valid_price(&price)).then(|| (trimmed.to_owned(), price))
        })
        .collect();
    let mut guard = live_prices().write().unwrap_or_else(|e| e.into_inner());
    guard.insert(key, valid);
}

fn pricing_document() -> &'static PricingDocument {
    static PRICING: OnceLock<PricingDocument> = OnceLock::new();
    PRICING.get_or_init(|| {
        serde_json::from_str(include_str!("../data/provider-model-prices.json"))
            .expect("provider-model-prices.json must remain valid")
    })
}

/// Returns the per-1M-token rates registered or bundled specifically for `provider`.
pub fn provider_price(provider: &str, model: &str) -> Option<ModelPrice> {
    let key = provider.to_ascii_lowercase().replace('-', "_");
    let lower = provider.to_ascii_lowercase();
    if let Some(price) = live_prices()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
        .and_then(|models| models.get(model))
        .copied()
    {
        return Some(price);
    }
    let document = pricing_document();
    document
        .providers
        .get(&key)
        .or_else(|| document.providers.get(&lower))
        .and_then(|models| models.get(model))
        .copied()
}

/// Returns whether `provider`'s bundled or live price table marks `model` as zero-cost.
pub fn is_free_for_provider(provider: &str, model: &str) -> Option<bool> {
    provider_price(provider, model).map(|p| p.input == 0.0 && p.output == 0.0)
}

/// Look up token pricing rates for `model` under `provider`, falling back across known providers.
pub fn lookup(provider: &str, model: &str) -> Option<ModelPrice> {
    if let Some(price) = provider_price(provider, model) {
        return Some(price);
    }
    pricing_document()
        .providers
        .values()
        .find_map(|models| models.get(model))
        .copied()
}

/// Distinguish an unknown rate from a known price that rounds to zero.
pub fn has_price(provider: &str, model: &str) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_prices_override_static_and_reject_invalid_rates() {
        register_provider_prices(
            "pricing-test-provider",
            [
                (
                    "valid-model".to_owned(),
                    ModelPrice {
                        input: 2.0,
                        output: 4.0,
                        cache_read: Some(0.5),
                        cache_write: Some(2.5),
                    },
                ),
                (
                    "negative-model".to_owned(),
                    ModelPrice {
                        input: -1.0,
                        output: 4.0,
                        cache_read: None,
                        cache_write: None,
                    },
                ),
                (
                    "nan-model".to_owned(),
                    ModelPrice {
                        input: f64::NAN,
                        output: 1.0,
                        cache_read: None,
                        cache_write: None,
                    },
                ),
            ],
        );
        // 500k fresh + 500k cache read + 250k completion = 1.0 + 0.25 + 1.0 = $2.25
        let cost = estimate_cost_micro_usd(
            "pricing-test-provider",
            "valid-model",
            1_000_000,
            250_000,
            500_000,
            0,
        );
        assert_eq!(cost, 2_250_000);
        assert_eq!(
            estimate_cost_micro_usd("pricing-test-provider", "negative-model", 1000, 1000, 0, 0),
            0
        );
        assert_eq!(
            estimate_cost_micro_usd("pricing-test-provider", "nan-model", 1000, 1000, 0, 0),
            0
        );
    }

    #[test]
    fn is_free_for_provider_checks_opencode_bundled_prices() {
        assert_eq!(is_free_for_provider("opencode", "big-pickle"), Some(true));
        assert_eq!(is_free_for_provider("opencode", "cat-jam-free"), Some(true));
        assert_eq!(
            is_free_for_provider("opencode", "claude-opus-4-6"),
            Some(false)
        );
        assert_eq!(is_free_for_provider("opencode", "nonexistent-model"), None);
    }
}
