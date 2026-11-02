//! LLM usage buckets share the trace/rollup boundary used by cohort analytics.
use rushdino_common::Result;
use sqlx::{Row, SqlitePool};

use super::rollup;

pub struct UsageBucket {
    pub bucket: String,
    pub provider: String,
    pub model: String,
    pub calls: i64,
    pub prompt: i64,
    pub completion: i64,
    pub cache_read: i64,
    pub cost_micro_usd: i64,
    pub duration_sum: i64,
    pub duration_count: i64,
    pub ttft_sum: i64,
    pub ttft_count: i64,
}

/// Rolled-up days preserve TTFT sums/counts but not exact duration sums. A partial
/// boundary day uses retained spans when available, matching cohort analytics.
pub async fn buckets(
    pool: &SqlitePool,
    since: &str,
    format: &str,
    modifier: &str,
) -> Result<Vec<UsageBucket>> {
    let mark = rollup::watermark(pool).await?;
    let boundary = rollup::partial_day(pool, &mark, &Some(since.to_owned())).await?;
    let rows = sqlx::query(
        "WITH calls AS ( \
           SELECT started_at AS time, COALESCE(provider, '') AS provider, COALESCE(model, '') AS model, \
             1 AS calls, COALESCE(prompt_tokens, 0) AS prompt, COALESCE(completion_tokens, 0) AS completion, \
             COALESCE(cache_read_tokens, 0) AS cache_read, COALESCE(cost_micro_usd, 0) AS cost, \
             COALESCE(duration_ms, 0) AS duration_sum, duration_ms IS NOT NULL AS duration_count, \
             CASE WHEN json_valid(attributes_json) THEN CASE \
               WHEN json_type(attributes_json, '$.ttftMs') = 'integer' \
                 AND typeof(json_extract(attributes_json, '$.ttftMs')) = 'integer' \
                 AND json_extract(attributes_json, '$.ttftMs') >= 0 \
               THEN json_extract(attributes_json, '$.ttftMs') END END AS ttft_ms, \
             0 AS ttft_sum, 0 AS ttft_count \
           FROM trace_spans WHERE kind = 'llm_call' AND julianday(started_at) >= julianday(?1) \
             AND (?4 IS NULL OR substr(started_at, 1, 10) > ?4 OR substr(started_at, 1, 10) = ?5) \
           UNION ALL \
           SELECT day AS time, provider, model, call_count, prompt_tokens, completion_tokens, \
             cache_read_tokens, cost_micro_usd, 0, 0, NULL, ttft_sum_ms, ttft_count \
           FROM trace_purpose_rollups WHERE kind = 'llm_call' AND day <= ?4 \
             AND day >= substr(?1, 1, 10) AND (?5 IS NULL OR day <> ?5) \
         ) SELECT strftime(?2, time, ?3) AS bucket, provider, model, SUM(calls) AS calls, \
           SUM(prompt) AS prompt, SUM(completion) AS completion, SUM(cache_read) AS cache_read, \
           SUM(cost) AS cost, SUM(duration_sum) AS duration_sum, SUM(duration_count) AS duration_count, \
           SUM(COALESCE(ttft_ms, 0) + ttft_sum) AS ttft_sum, \
           SUM(CASE WHEN ttft_ms IS NULL THEN 0 ELSE 1 END + ttft_count) AS ttft_count \
         FROM calls GROUP BY bucket, provider, model",
    )
    .bind(since)
    .bind(format)
    .bind(modifier)
    .bind(mark)
    .bind(boundary)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| UsageBucket {
            bucket: row.get("bucket"),
            provider: row.get("provider"),
            model: row.get("model"),
            calls: row.get("calls"),
            prompt: row.get("prompt"),
            completion: row.get("completion"),
            cache_read: row.get("cache_read"),
            cost_micro_usd: row.get("cost"),
            duration_sum: row.get("duration_sum"),
            duration_count: row.get("duration_count"),
            ttft_sum: row.get("ttft_sum"),
            ttft_count: row.get("ttft_count"),
        })
        .collect())
}

#[cfg(test)]
#[path = "usage_tests.rs"]
mod tests;
