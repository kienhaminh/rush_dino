//! Estimate request cost from the bundled per-model price table.
use std::{collections::BTreeMap, sync::OnceLock};

use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct PricingDocument {
    providers: BTreeMap<String, BTreeMap<String, ModelPrice>>,
}

#[derive(Debug, Deserialize)]
struct ModelPrice {
    input: f64,
    output: f64,
}

pub(crate) fn compute_usage_costs(
    provider: &str,
    model: &str,
    prompt_tokens: i64,
    completion_tokens: i64,
) -> (f64, f64) {
    let provider_key = provider.to_ascii_lowercase().replace('-', "_");
    let prices = pricing_document().providers.get(&provider_key).or_else(|| {
        pricing_document()
            .providers
            .get(&provider.to_ascii_lowercase())
    });
    let Some(provider_prices) = prices else {
        return (0.0, 0.0);
    };
    let Some(model_prices) = provider_prices.get(model) else {
        return (0.0, 0.0);
    };

    (
        (prompt_tokens as f64 * model_prices.input) / 1_000_000.0,
        (completion_tokens as f64 * model_prices.output) / 1_000_000.0,
    )
}

pub(crate) fn usage_cost_usd(provider: &str, model: &str, prompt: u64, completion: u64) -> f64 {
    let (input, output) = compute_usage_costs(
        provider,
        model,
        i64::try_from(prompt).unwrap_or(i64::MAX),
        i64::try_from(completion).unwrap_or(i64::MAX),
    );
    input + output
}

fn pricing_document() -> &'static PricingDocument {
    static PRICING: OnceLock<PricingDocument> = OnceLock::new();
    PRICING.get_or_init(|| {
        serde_json::from_str(include_str!("../data/provider-model-prices.json"))
            .expect("provider-model-prices.json must remain valid")
    })
}
