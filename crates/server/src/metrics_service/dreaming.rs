//! Operator-facing Dream outcomes and their supporting task samples.
#[path = "dreaming_proposals.rs"]
pub mod proposals;
use super::{MetricsQuery, Window};
use crate::state::AppState;
use chrono::Utc;
use rushdino_agent::dreaming::{
    impact::{self, Sample},
    telemetry::{self, StageUsage},
};
use rushdino_common::Result;
use serde::Serialize;
use sqlx::Row;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    summary: Summary,
    issues: Vec<Issue>,
    runs: Vec<Run>,
    detectors: Vec<Detector>,
    learning: proposals::Learning,
    proposals: Vec<proposals::Proposal>,
}
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Summary {
    cycles: i64,
    tokens: i64,
    cost_usd: Option<f64>,
    improved: i64,
    measuring: i64,
    reopened: i64,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Issue {
    id: String,
    agent_id: String,
    detector: String,
    priority: i64,
    status: String,
    tasks: i64,
    occurrences: i64,
    finding: Option<String>,
    action: Option<String>,
    checks: Vec<String>,
    trace_ids: Vec<String>,
    cost_usd: Option<f64>,
    before: Sample,
    after: Sample,
    savings_usd: Option<f64>,
    break_even_tasks: Option<f64>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    id: String,
    started_at: String,
    duration_ms: Option<i64>,
    status: String,
    tokens: i64,
    trace_id: Option<String>,
    cost_usd: Option<f64>,
    stages: Vec<StageUsage>,
}
#[derive(Serialize)]
struct Detector {
    detector: String,
    reviewed: i64,
    dismissed: i64,
}

pub async fn collect(state: &AppState, query: MetricsQuery) -> Result<Response> {
    let window = Window::new(
        query.range.as_deref().unwrap_or("7d"),
        query.tz_offset_minutes.unwrap_or(0).clamp(-840, 840),
        Utc::now(),
    )?;
    let pool = state.pool();
    let pool = pool.as_ref();
    let aggregate = sqlx::query(
        "WITH cycles AS (
             SELECT r.tokens,r.trace_id,
                    CASE WHEN COUNT(s.span_id)>0 AND COUNT(s.cost_micro_usd)=COUNT(s.span_id)
                         THEN SUM(s.cost_micro_usd)/1000000.0 END AS cost
             FROM dream_runs r LEFT JOIN trace_spans s ON s.trace_id=r.trace_id AND s.kind='llm_call'
             WHERE julianday(r.started_at)>=julianday(?1) AND julianday(r.started_at)<julianday(?2)
             GROUP BY r.id
         )
         SELECT COUNT(*) AS cycles, COALESCE(SUM(tokens),0) AS tokens,
                SUM(cost IS NULL AND NOT (tokens=0 AND trace_id IS NULL)) AS unknown,
                SUM(COALESCE(cost,0)) AS cost FROM cycles")
        .bind(&window.since)
        .bind(&window.until_exclusive)
        .fetch_one(pool)
        .await?;
    let counts = sqlx::query(
        "SELECT COALESCE(SUM(status='improved'),0) AS improved,
                COALESCE(SUM(status='measuring'),0) AS measuring,
                COALESCE(SUM(status='reopened'),0) AS reopened
         FROM dream_issues
         WHERE julianday(updated_at)>=julianday(?1) AND julianday(updated_at)<julianday(?2)",
    )
    .bind(&window.since)
    .bind(&window.until_exclusive)
    .fetch_one(pool)
    .await?;
    let cycles: i64 = aggregate.try_get("cycles")?;
    let unknown: Option<i64> = aggregate.try_get("unknown")?;
    let summary = Summary {
        cycles,
        tokens: aggregate.try_get("tokens")?,
        cost_usd: if cycles > 0 && unknown == Some(0) {
            aggregate.try_get("cost")?
        } else {
            None
        },
        improved: counts.try_get("improved")?,
        measuring: counts.try_get("measuring")?,
        reopened: counts.try_get("reopened")?,
    };
    let rows = sqlx::query(
        "SELECT id,started_at,status,tokens,trace_id,
                CAST(ROUND((julianday(finished_at)-julianday(started_at))*86400000) AS INTEGER) AS duration_ms
         FROM dream_runs
         WHERE julianday(started_at)>=julianday(?1) AND julianday(started_at)<julianday(?2)
         ORDER BY started_at DESC LIMIT 100")
        .bind(&window.since)
        .bind(&window.until_exclusive)
        .fetch_all(pool)
        .await?;
    let mut runs = Vec::new();
    for row in rows {
        let trace_id: Option<String> = row.try_get("trace_id")?;
        let stages = if let Some(id) = trace_id.as_deref() {
            telemetry::stages(pool, id).await?
        } else {
            Vec::new()
        };
        let tokens: i64 = row.try_get("tokens")?;
        let cost_usd = if stages.is_empty() {
            if tokens == 0 && trace_id.is_none() {
                Some(0.0)
            } else {
                None
            }
        } else {
            stages.iter().map(|s| s.cost_usd).sum::<Option<f64>>()
        };
        runs.push(Run {
            id: row.try_get("id")?,
            started_at: row.try_get("started_at")?,
            duration_ms: row.try_get("duration_ms")?,
            status: row.try_get("status")?,
            tokens,
            trace_id,
            cost_usd,
            stages,
        });
    }
    let rows = sqlx::query(
        "SELECT id,agent_id,detector,signature,model,cohort,priority,status,tasks,occurrences,
                finding,action,steps_json
         FROM dream_issues
         WHERE julianday(updated_at)>=julianday(?1) AND julianday(updated_at)<julianday(?2)
         ORDER BY priority, updated_at DESC LIMIT 100",
    )
    .bind(&window.since)
    .bind(&window.until_exclusive)
    .fetch_all(pool)
    .await?;
    // Aggregate lifetime issue costs in one pass, independently of the display window.
    let costs = sqlx::query(
        "SELECT json_extract(s.attributes_json,'$.dreamIssue') AS issue_id,
                CASE WHEN COUNT(s.cost_micro_usd)=COUNT(*) THEN SUM(s.cost_micro_usd)/1000000.0 END AS cost
         FROM dream_runs r JOIN trace_spans s ON s.trace_id=r.trace_id
         WHERE s.kind='llm_call' AND json_valid(s.attributes_json)
           AND json_extract(s.attributes_json,'$.dreamIssue') IS NOT NULL
         GROUP BY issue_id")
        .fetch_all(pool).await?;
    let mut issue_costs = std::collections::HashMap::new();
    for cost in costs {
        issue_costs.insert(
            cost.try_get::<String, _>("issue_id")?,
            cost.try_get::<Option<f64>, _>("cost")?,
        );
    }
    let mut issues = Vec::new();
    for row in rows {
        let id: String = row.try_get("id")?;
        let agent_id: String = row.try_get("agent_id")?;
        let detector: String = row.try_get("detector")?;
        let signature: String = row.try_get("signature")?;
        let model: String = row.try_get("model")?;
        let cohort: String = row.try_get("cohort")?;
        let status: String = row.try_get("status")?;
        let trace_json: Vec<String> = sqlx::query_scalar(
            "SELECT t.trace_ids FROM dream_tasks t JOIN dream_task_signals s ON s.task_id=t.task_id
             WHERE t.agent_id=?1 AND t.model=?2 AND t.cohort=?3 AND s.detector=?4 AND s.signature=?5
             ORDER BY t.started_at DESC LIMIT 5",
        )
        .bind(&agent_id)
        .bind(&model)
        .bind(&cohort)
        .bind(&detector)
        .bind(&signature)
        .fetch_all(pool)
        .await?;
        let mut trace_ids = Vec::new();
        for json in trace_json {
            for trace in serde_json::from_str::<Vec<String>>(&json).unwrap_or_default() {
                if !trace_ids.contains(&trace) {
                    trace_ids.push(trace);
                }
            }
        }
        let cost_usd = issue_costs.get(&id).copied().flatten();
        let (before, after) = impact::samples(pool, &id).await?;
        let savings_usd = match (before.cost_usd, after.cost_usd) {
            (Some(b), Some(a))
                if before.tasks >= 5
                    && after.tasks >= 5
                    && matches!(status.as_str(), "measuring" | "improved") =>
            {
                Some(b - a)
            }
            _ => None,
        };
        let break_even_tasks = match (cost_usd, savings_usd) {
            (Some(cost), Some(savings)) if savings > 0.0 => Some((cost / savings).ceil()),
            _ => None,
        };
        issues.push(Issue {
            id,
            agent_id,
            detector,
            priority: row.try_get("priority")?,
            status,
            tasks: row.try_get("tasks")?,
            occurrences: row.try_get("occurrences")?,
            finding: row.try_get("finding")?,
            action: row.try_get("action")?,
            checks: serde_json::from_str(&row.try_get::<String, _>("steps_json")?)
                .unwrap_or_default(),
            trace_ids,
            cost_usd,
            before,
            after,
            savings_usd,
            break_even_tasks,
        });
    }
    let rows = sqlx::query(
        "SELECT i.detector,COUNT(*) AS reviewed,SUM(r.verdict='dismissed') AS dismissed
         FROM dream_reviews r JOIN dream_issues i ON i.id=r.issue_id
         WHERE r.verdict!='deferred' AND julianday(r.created_at)>=julianday(?1)
           AND julianday(r.created_at)<julianday(?2)
         GROUP BY i.detector ORDER BY i.detector",
    )
    .bind(&window.since)
    .bind(&window.until_exclusive)
    .fetch_all(pool)
    .await?;
    let detectors = rows
        .into_iter()
        .map(|r| {
            Ok(Detector {
                detector: r.try_get("detector")?,
                reviewed: r.try_get("reviewed")?,
                dismissed: r.try_get("dismissed")?,
            })
        })
        .collect::<std::result::Result<Vec<_>, sqlx::Error>>()?;
    let (learning, proposals) = proposals::window(
        state,
        &window.since,
        &window.until_exclusive,
        summary.cost_usd,
    )
    .await?;
    Ok(Response {
        learning,
        proposals,
        summary,
        issues,
        runs,
        detectors,
    })
}
