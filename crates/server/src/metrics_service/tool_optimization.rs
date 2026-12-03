//! Per-tool timing and quality summaries for the bounded metrics window.
use std::collections::BTreeMap;

use rushdino_common::Result;
use serde::Serialize;
use sqlx::{Row, SqliteConnection};

use super::{Window, JUDGE_LOW_THRESHOLD};

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolOptimizationMetrics {
    pub tools: Vec<ToolOptimization>,
}

#[derive(Debug, Clone, Serialize)]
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

#[derive(Debug, Clone, Serialize)]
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

pub(crate) async fn collect(
    conn: &mut SqliteConnection,
    window: &Window,
) -> Result<ToolOptimizationMetrics> {
    let bucket_rows = sqlx::query(
        "SELECT tool_name, strftime(?1, created_at, ?2) AS bucket, \
                COUNT(*) AS calls, \
                COALESCE(SUM(status = 'succeeded'), 0) AS succeeded, \
                COALESCE(SUM(status = 'failed'), 0) AS failed, \
                COALESCE(SUM(status = 'blocked'), 0) AS blocked, \
                COALESCE(SUM(status = 'running'), 0) AS running, \
                COALESCE(SUM(judge_status = 'evaluated'), 0) AS judged, \
                COALESCE(SUM(judge_status = 'evaluated' AND relevance < ?5), 0) AS irrelevant, \
                COALESCE(SUM(judge_status = 'evaluated' AND arguments_alignment < ?5), 0) \
                    AS argument_mismatch, \
                COALESCE(SUM(judge_status = 'evaluated' AND usefulness < ?5), 0) AS unhelpful \
         FROM tool_invocations \
         WHERE created_at >= ?3 AND created_at < ?4 \
         GROUP BY tool_name, bucket \
         ORDER BY tool_name, bucket",
    )
    .bind(window.unit.sql_format())
    .bind(&window.modifier)
    .bind(&window.since)
    .bind(&window.until_exclusive)
    .bind(JUDGE_LOW_THRESHOLD)
    .fetch_all(&mut *conn)
    .await?;

    let duration_rows = sqlx::query(
        "SELECT tool_name, duration_ms, COUNT(*) AS calls \
         FROM tool_invocations \
         WHERE created_at >= ?1 AND created_at < ?2 \
           AND status IN ('succeeded', 'failed') \
           AND duration_ms >= 0 \
         GROUP BY tool_name, duration_ms \
         ORDER BY tool_name, duration_ms",
    )
    .bind(&window.since)
    .bind(&window.until_exclusive)
    .fetch_all(&mut *conn)
    .await?;

    let mut tools: BTreeMap<String, ToolAggregate> = BTreeMap::new();
    for row in bucket_rows {
        let name: String = row.get("tool_name");
        let calls: i64 = row.get("calls");
        let aggregate = tools.entry(name).or_default();
        aggregate.calls += calls;
        aggregate.succeeded += row.get::<i64, _>("succeeded");
        aggregate.failed += row.get::<i64, _>("failed");
        aggregate.blocked += row.get::<i64, _>("blocked");
        aggregate.running += row.get::<i64, _>("running");
        aggregate.quality.push(ToolOptimizationQualityBucket {
            bucket: row.get("bucket"),
            calls,
            judged: row.get("judged"),
            irrelevant: row.get("irrelevant"),
            argument_mismatch: row.get("argument_mismatch"),
            unhelpful: row.get("unhelpful"),
        });
    }

    let mut duration_totals: BTreeMap<String, Vec<(i64, i64)>> = BTreeMap::new();
    for row in duration_rows {
        let name: String = row.get("tool_name");
        let duration_ms: i64 = row.get("duration_ms");
        let calls: i64 = row.get("calls");
        let aggregate = tools.entry(name.clone()).or_default();
        aggregate.timed_calls += calls;
        aggregate.total_duration_ms += duration_ms * calls;
        duration_totals
            .entry(name)
            .or_default()
            .push((duration_ms, calls));
    }

    for (name, histogram) in duration_totals {
        if let Some(aggregate) = tools.get_mut(&name) {
            let nearest_rank = aggregate.timed_calls - aggregate.timed_calls / 20;
            let mut cumulative = 0_i64;
            for (duration_ms, calls) in histogram {
                cumulative += calls;
                if cumulative >= nearest_rank {
                    aggregate.p95_duration_ms = Some(duration_ms);
                    break;
                }
            }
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
