use rushdino_providers::types::Usage;

pub fn estimate_cost_micro_usd(provider: &str, model: &str, usage: &Usage) -> i64 {
    rushdino_common::pricing::estimate_cost_micro_usd(
        provider,
        model,
        i64::from(usage.prompt_tokens),
        i64::from(usage.completion_tokens),
        i64::from(usage.cache_read_tokens.unwrap_or(0)),
        i64::from(usage.cache_write_tokens.unwrap_or(0)),
    )
}
