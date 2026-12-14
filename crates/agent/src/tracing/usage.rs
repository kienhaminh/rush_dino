//! LLM usage buckets share the trace/rollup boundary used by cohort analytics.
use rushdino_common::Result;
use sqlx::{Row, SqlitePool};

use super::rollup;

// Inline this projection so the caller can restrict it by time or trace ID.
// The persisted spans and daily summaries keep their original attribution.
pub const USAGE_SPANS: &str = include_str!("usage_spans.sql");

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

pub struct BotUsage {
    pub agent_id: String,
    pub total_tokens: i64,
    pub turns: Option<i64>,
    pub cost_micro_usd: Option<i64>,
}

/// Use the same partial-day boundary as the timeline. For each rolled bot/day, use the
/// detailed calls only if they reconcile with that aggregate. Reconcile by
/// recorded ID before grouping the retained calls by their recovered owners. A few pinned spans must
/// never stand in for an entire day. Rollups alone lack trace IDs and pricing coverage.
pub async fn bots(pool: &SqlitePool, since: &str) -> Result<Vec<BotUsage>> {
    let mark = rollup::watermark(pool).await?;
    let boundary = rollup::partial_day(pool, &mark, &Some(since.to_owned())).await?;
    let rows = sqlx::query(&format!(
        "WITH detail AS ( \
           SELECT substr(started_at, 1, 10) AS day, COALESCE(agent_id, '') AS agent_id, usage_agent_id, trace_id, \
             COALESCE(provider, '') AS provider, COALESCE(model, '') AS model, \
             COALESCE(prompt_tokens, 0) + COALESCE(completion_tokens, 0) AS tokens, cost_micro_usd AS cost \
           FROM ({USAGE_SPANS}) WHERE kind = 'llm_call' AND started_at >= ?1 \
         ), daily AS ( \
           SELECT day, agent_id, SUM(call_count) AS calls, SUM(prompt_tokens + completion_tokens) AS tokens, \
             SUM(cost_micro_usd) AS cost FROM trace_purpose_rollups \
           WHERE kind = 'llm_call' AND day >= substr(?1, 1, 10) AND day <= ?2 AND (?3 IS NULL OR day <> ?3) \
           GROUP BY day, agent_id \
         ), retained AS ( \
           SELECT day, agent_id FROM detail JOIN daily USING (day, agent_id) \
           GROUP BY day, agent_id, daily.calls, daily.tokens, daily.cost \
           HAVING COUNT(*) = daily.calls AND SUM(detail.tokens) = daily.tokens \
             AND SUM(COALESCE(detail.cost, 0)) = daily.cost \
         ), calls AS ( \
           SELECT usage_agent_id AS agent_id, trace_id, tokens, cost, 0 AS rolled, provider, model FROM detail \
           WHERE ?2 IS NULL OR day > ?2 OR day = ?3 OR (day, agent_id) IN (SELECT * FROM retained) \
           UNION ALL \
           SELECT agent_id, NULL, tokens, cost, 1, NULL, NULL FROM daily \
           WHERE (day, agent_id) NOT IN (SELECT * FROM retained) \
         ) SELECT agent_id, SUM(tokens) AS tokens, COUNT(DISTINCT trace_id) AS turns, \
             SUM(cost) AS cost, MAX(rolled) AS rolled, SUM(cost IS NULL) AS unpriced, \
             json_group_array(DISTINCT json_array(provider, model)) \
               FILTER (WHERE rolled = 0 AND cost = 0 AND tokens > 0) AS zero_prices \
           FROM calls GROUP BY agent_id ORDER BY tokens DESC, agent_id",
    ))
    .bind(since)
    .bind(mark)
    .bind(boundary)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let rolled = row.get::<i64, _>("rolled") != 0;
            // Historical traces encode missing rates and rounded micro-dollar amounts
            // identically. Only check distinct zero-cost models with measured usage.
            let priced = !rolled
                && row.get::<i64, _>("unpriced") == 0
                && serde_json::from_str::<Vec<(String, String)>>(row.get("zero_prices")).is_ok_and(
                    |pairs| {
                        pairs.iter().all(|(provider, model)| {
                            rushdino_common::pricing::has_price(provider, model)
                        })
                    },
                );
            BotUsage {
                agent_id: row.get("agent_id"),
                total_tokens: row.get("tokens"),
                turns: (!rolled).then(|| row.get("turns")),
                cost_micro_usd: priced.then(|| row.get("cost")),
            }
        })
        .collect())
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
           FROM trace_spans WHERE kind = 'llm_call' AND started_at >= ?1 \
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
