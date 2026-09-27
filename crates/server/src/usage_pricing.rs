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

pub(crate) fn usage_cost_usd(
    provider: &str,
    model: &str,
    prompt: u64,
    completion: u64,
) -> Option<f64> {
    if !rushdino_common::pricing::is_priced(provider, model) {
        return None;
    }
    let (input, output) = compute_usage_costs(
        provider,
        model,
        i64::try_from(prompt).unwrap_or(i64::MAX),
        i64::try_from(completion).unwrap_or(i64::MAX),
    );
    Some(input + output)
}
