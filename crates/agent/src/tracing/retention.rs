use std::collections::BTreeMap;

use chrono::{DateTime, Duration, Utc};
use sqlx::{Row, SqlitePool};

use rushdino_common::Result;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RetentionReport {
    pub days_rolled_up: Vec<String>,
    pub spans_deleted: u64,
}

#[derive(Default)]
struct Bucket {
    span_count: i64,
    failure_count: i64,
    failures_by_class: BTreeMap<String, i64>,
    prompt_tokens: i64,
    completion_tokens: i64,
    cache_read_tokens: i64,
    cache_write_tokens: i64,
    cost_micro_usd: i64,
    durations: Vec<i64>,
}

type BucketKey = (String, String, String, String);

/// Rolls completed days past the last rollup into `trace_daily_aggregates`, then
/// deletes unpinned spans older than `retention_days` whose day is rolled up.
pub async fn run(
    pool: &SqlitePool,
    retention_days: u32,
    now: DateTime<Utc>,
) -> Result<RetentionReport> {
    const DELETE_CHUNK_SIZE: i64 = 1000;
    let today = now.date_naive().to_string();
    let cutoff = (now - Duration::days(i64::from(retention_days)))
        .date_naive()
        .to_string();

    // Read spans and compute rollups OUTSIDE `BEGIN IMMEDIATE` so active chat/tool writes
    // are never blocked while historical spans are scanned and aggregated.
    let watermark: Option<String> =
        sqlx::query_scalar("SELECT MAX(day) FROM trace_daily_aggregates")
            .fetch_one(pool)
            .await?;
    let (rows, purpose_rollups) = tokio::try_join!(
        sqlx::query(
            "SELECT substr(started_at, 1, 10) AS day, \
             COALESCE(agent_id, '') AS agent_id, COALESCE(model, '') AS model, kind, status, \
             failure_class, prompt_tokens, completion_tokens, cache_read_tokens, cache_write_tokens, \
             cost_micro_usd, duration_ms \
             FROM trace_spans WHERE substr(started_at, 1, 10) < ?1 \
             AND (?2 IS NULL OR substr(started_at, 1, 10) > ?2)",
        )
        .bind(&today)
        .bind(&watermark)
        .fetch_all(pool),
        async {
            super::rollup::compute_purpose_rollups(pool, &today, watermark.as_deref())
                .await
                .map_err(|err| sqlx::Error::Protocol(err.to_string()))
        },
    )?;

    let mut buckets: BTreeMap<BucketKey, Bucket> = BTreeMap::new();
    for row in rows {
        let key = (
            row.get("day"),
            row.get("agent_id"),
            row.get("model"),
            row.get("kind"),
        );
        let bucket = buckets.entry(key).or_default();
        bucket.span_count += 1;
        if row.get::<String, _>("status") == "error" {
            bucket.failure_count += 1;
            let class: Option<String> = row.get("failure_class");
            *bucket
                .failures_by_class
                .entry(class.unwrap_or_else(|| "unclassified".to_owned()))
                .or_default() += 1;
        }
        let sum = |column: &str| row.get::<Option<i64>, _>(column).unwrap_or(0);
        bucket.prompt_tokens += sum("prompt_tokens");
        bucket.completion_tokens += sum("completion_tokens");
        bucket.cache_read_tokens += sum("cache_read_tokens");
        bucket.cache_write_tokens += sum("cache_write_tokens");
        bucket.cost_micro_usd += sum("cost_micro_usd");
        if let Some(duration) = row.get::<Option<i64>, _>("duration_ms") {
            bucket.durations.push(duration);
        }
    }

    let created_at = now.to_rfc3339();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    super::rollup::write_purpose_rollups(&mut tx, purpose_rollups, &created_at).await?;
    let mut days_rolled_up: Vec<String> = Vec::new();
    for ((day, agent, model, kind), mut bucket) in buckets {
        bucket.durations.sort_unstable();
        sqlx::query(
            "INSERT INTO trace_daily_aggregates (day, agent_id, model, kind, span_count, \
             failure_count, failures_by_class_json, prompt_tokens, completion_tokens, cache_read_tokens, \
             cache_write_tokens, cost_micro_usd, latency_p50_ms, latency_p95_ms, latency_p99_ms, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
        )
        .bind(&day)
        .bind(agent)
        .bind(model)
        .bind(kind)
        .bind(bucket.span_count)
        .bind(bucket.failure_count)
        .bind(serde_json::to_string(&bucket.failures_by_class).unwrap_or_else(|_| "{}".into()))
        .bind(bucket.prompt_tokens)
        .bind(bucket.completion_tokens)
        .bind(bucket.cache_read_tokens)
        .bind(bucket.cache_write_tokens)
        .bind(bucket.cost_micro_usd)
        .bind(percentile(&bucket.durations, 50))
        .bind(percentile(&bucket.durations, 95))
        .bind(percentile(&bucket.durations, 99))
        .bind(&created_at)
        .execute(&mut *tx)
        .await?;
        if days_rolled_up.last() != Some(&day) {
            days_rolled_up.push(day);
        }
    }
    let rolled_through: Option<String> =
        sqlx::query_scalar("SELECT MAX(day) FROM trace_daily_aggregates")
            .fetch_one(&mut *tx)
            .await?;
    tx.commit().await?;

    let mut spans_deleted = 0u64;
    if let Some(rolled_through) = rolled_through {
        loop {
            let mut del_tx = pool.begin_with("BEGIN IMMEDIATE").await?;
            let deleted = sqlx::query(
                "DELETE FROM trace_spans WHERE rowid IN ( \
                     SELECT rowid FROM trace_spans WHERE retention_pin = 0 \
                     AND substr(started_at, 1, 10) < ?1 AND substr(started_at, 1, 10) <= ?2 \
                     LIMIT ?3 \
                 )",
            )
            .bind(&cutoff)
            .bind(&rolled_through)
            .bind(DELETE_CHUNK_SIZE)
            .execute(&mut *del_tx)
            .await?
            .rows_affected();
            del_tx.commit().await?;
            spans_deleted += deleted;
            if deleted < DELETE_CHUNK_SIZE as u64 {
                break;
            }
        }
        loop {
            let mut link_tx = pool.begin_with("BEGIN IMMEDIATE").await?;
            let deleted = sqlx::query(
                "DELETE FROM trace_message_links WHERE rowid IN ( \
                     SELECT rowid FROM trace_message_links WHERE substr(created_at, 1, 10) < ?1 \
                     AND NOT EXISTS (SELECT 1 FROM trace_spans s WHERE s.trace_id = trace_message_links.trace_id) \
                     LIMIT ?2 \
                 )",
            )
            .bind(&cutoff)
            .bind(DELETE_CHUNK_SIZE)
            .execute(&mut *link_tx)
            .await?
            .rows_affected();
            link_tx.commit().await?;
            if deleted < DELETE_CHUNK_SIZE as u64 {
                break;
            }
        }
    }
    // Associations can precede asynchronously flushed spans. Only sweep old
    // orphans, including those whose spans were dropped before ever reaching disk.
    loop {
        let mut service_tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        let deleted = sqlx::query(
            "DELETE FROM trace_bot_services WHERE rowid IN ( \
                 SELECT rowid FROM trace_bot_services WHERE created_at < ?1 \
                 AND NOT EXISTS (SELECT 1 FROM trace_spans s WHERE s.trace_id = trace_bot_services.trace_id) \
                 LIMIT ?2 \
             )",
        )
        .bind(&cutoff)
        .bind(DELETE_CHUNK_SIZE)
        .execute(&mut *service_tx)
        .await?
        .rows_affected();
        service_tx.commit().await?;
        if deleted < DELETE_CHUNK_SIZE as u64 {
            break;
        }
    }
    Ok(RetentionReport {
        days_rolled_up,
        spans_deleted,
    })
}

pub(super) fn percentile(sorted: &[i64], pct: usize) -> Option<i64> {
    if sorted.is_empty() {
        return None;
    }
    let rank = (pct * sorted.len()).div_ceil(100).max(1);
    sorted.get(rank - 1).copied()
}
