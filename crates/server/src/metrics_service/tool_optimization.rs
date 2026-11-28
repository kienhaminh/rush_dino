//! Per-tool timing and quality summaries for the bounded metrics window.
use std::collections::BTreeMap;

use rushdino_common::Result;
use serde::Serialize;
use sqlx::{Row, SqlitePool};

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolOptimizationMetrics {
    pub tools: Vec<ToolOptimization>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolOptimization {
    pub name: String,
    pub calls: i64,
    pub succeeded: i64,
    pub failed: i64,
    pub blocked: i64,
    pub running: i64,
    pub timed_calls: i64,
    pub p95_duration_ms: Option<i64>,
    pub total_duration_ms: Option<i64>,
    pub quality: Vec<ToolOptimizationQualityBucket>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolOptimizationQualityBucket {
    pub bucket: String,
    pub calls: i64,
    pub judged: i64,
    pub irrelevant: i64,
    pub argument_mismatch: i64,
    pub unhelpful: i64,
}

#[derive(Default)]
struct ToolAggregate {
    calls: i64,
    succeeded: i64,
    failed: i64,
    blocked: i64,
    running: i64,
    timed_calls: i64,
    total_duration_ms: i64,
    p95_duration_ms: Option<i64>,
    quality: Vec<ToolOptimizationQualityBucket>,
}

pub async fn collect(
    pool: &SqlitePool,
    since: &str,
    until: &str,
    format: &str,
    modifier: &str,
) -> Result<ToolOptimizationMetrics> {
    let rows = sqlx::query(
        "SELECT tool_name, COUNT(*) AS calls, \
                SUM(status = 'succeeded') AS succeeded, \
                SUM(status = 'failed') AS failed, \
                SUM(status = 'blocked') AS blocked, \
                SUM(status = 'running') AS running, \
                SUM(CASE WHEN status IN ('succeeded', 'failed') \
                              AND duration_ms >= 0 THEN 1 ELSE 0 END) AS timed_calls, \
                COALESCE(SUM(CASE WHEN status IN ('succeeded', 'failed') \
                                       AND duration_ms >= 0 THEN duration_ms ELSE 0 END), 0) \
                    AS total_duration_ms \
         FROM tool_invocations \
         WHERE julianday(created_at) >= julianday(?1) \
           AND julianday(created_at) <= julianday(?2) \
         GROUP BY tool_name \
         ORDER BY tool_name",
    )
    .bind(since)
    .bind(until)
    .fetch_all(pool)
    .await?;

    let mut tools = BTreeMap::new();
    for row in rows {
        let name: String = row.get("tool_name");
        let timed_calls: i64 = row.get("timed_calls");
        tools.insert(
            name,
            ToolAggregate {
                calls: row.get("calls"),
                succeeded: row.get("succeeded"),
                failed: row.get("failed"),
                blocked: row.get("blocked"),
                running: row.get("running"),
                timed_calls,
                total_duration_ms: row.get("total_duration_ms"),
                ..Default::default()
            },
        );
    }

    let durations = sqlx::query(
        "SELECT tool_name, duration_ms, COUNT(*) AS calls \
         FROM tool_invocations \
         WHERE julianday(created_at) >= julianday(?1) \
           AND julianday(created_at) <= julianday(?2) \
           AND status IN ('succeeded', 'failed') \
           AND duration_ms >= 0 \
         GROUP BY tool_name, duration_ms \
         ORDER BY tool_name, duration_ms",
    )
    .bind(since)
    .bind(until)
    .fetch_all(pool)
    .await?;

    let mut current_tool = None::<String>;
    let mut cumulative = 0_i64;
    for row in durations {
        let name: String = row.get("tool_name");
        if current_tool.as_deref() != Some(name.as_str()) {
            current_tool = Some(name.clone());
            cumulative = 0;
        }
        cumulative += row.get::<i64, _>("calls");
        let duration_ms: i64 = row.get("duration_ms");
        if let Some(aggregate) = tools.get_mut(&name) {
            let nearest_rank = aggregate.timed_calls - aggregate.timed_calls / 20;
            if aggregate.p95_duration_ms.is_none() && cumulative >= nearest_rank {
                aggregate.p95_duration_ms = Some(duration_ms);
            }
        }
    }

    let quality_rows = sqlx::query(
        "SELECT tool_name, strftime(?1, created_at, ?2) AS bucket, \
                COUNT(*) AS calls, \
                COALESCE(SUM(judge_status = 'evaluated'), 0) AS judged, \
                COALESCE(SUM(judge_status = 'evaluated' AND relevance < 0.4), 0) \
                    AS irrelevant, \
                COALESCE(SUM(judge_status = 'evaluated' AND arguments_alignment < 0.4), 0) \
                    AS argument_mismatch, \
                COALESCE(SUM(judge_status = 'evaluated' AND usefulness < 0.4), 0) \
                    AS unhelpful \
         FROM tool_invocations \
         WHERE julianday(created_at) >= julianday(?3) \
           AND julianday(created_at) <= julianday(?4) \
         GROUP BY tool_name, bucket \
         ORDER BY tool_name, bucket",
    )
    .bind(format)
    .bind(modifier)
    .bind(since)
    .bind(until)
    .fetch_all(pool)
    .await?;

    for row in quality_rows {
        let name: String = row.get("tool_name");
        if let Some(aggregate) = tools.get_mut(&name) {
            aggregate.quality.push(ToolOptimizationQualityBucket {
                bucket: row.get("bucket"),
                calls: row.get("calls"),
                judged: row.get("judged"),
                irrelevant: row.get("irrelevant"),
                argument_mismatch: row.get("argument_mismatch"),
                unhelpful: row.get("unhelpful"),
            });
        }
    }

    Ok(ToolOptimizationMetrics {
        tools: tools
            .into_iter()
            .map(|(name, aggregate)| ToolOptimization {
                name,
                calls: aggregate.calls,
                succeeded: aggregate.succeeded,
                failed: aggregate.failed,
                blocked: aggregate.blocked,
                running: aggregate.running,
                timed_calls: aggregate.timed_calls,
                p95_duration_ms: aggregate.p95_duration_ms,
                total_duration_ms: (aggregate.timed_calls > 0)
                    .then_some(aggregate.total_duration_ms),
                quality: aggregate.quality,
            })
            .collect(),
    })
}
