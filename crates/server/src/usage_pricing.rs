//! Estimate request cost from the bundled per-model price table.
use rushdino_common::pricing::estimate_cost_usd;

pub(crate) fn compute_usage_costs(
    provider: &str,
    model: &str,
    prompt_tokens: i64,
    completion_tokens: i64,
) -> (f64, f64) {
    estimate_cost_usd(provider, model, prompt_tokens, completion_tokens)
}
