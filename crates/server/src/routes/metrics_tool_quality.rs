use rushdino_common::Result;
use serde::Serialize;
use sqlx::{Row, SqlitePool};

use super::metrics::LabelCount;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolQualityMetrics {
    pub recorded_calls: i64,
    pub completed_calls: i64,
    pub judged_calls: i64,
    pub repeated_calls: i64,
    pub likely_irrelevant: i64,
    pub likely_argument_mismatch: i64,
    pub likely_unhelpful: i64,
    pub technical_failures: Vec<LabelCount>,
    pub judge_statuses: Vec<LabelCount>,
    pub by_tool: Vec<QualityGroup>,
    pub by_source: Vec<QualityGroup>,
    pub by_agent: Vec<QualityGroup>,
    pub recent_calls: Vec<CallQuality>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QualityGroup {
    pub label: String,
    pub calls: i64,
    pub errors: i64,
    pub blocked: i64,
    pub judged: i64,
    pub avg_relevance: Option<f64>,
    pub avg_arguments_alignment: Option<f64>,
    pub avg_usefulness: Option<f64>,
    pub likely_irrelevant: i64,
    pub likely_argument_mismatch: i64,
    pub likely_unhelpful: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallQuality {
    pub id: String,
    pub tool_call_id: String,
    pub trace_id: Option<String>,
    pub span_id: Option<String>,
    pub agent_id: String,
    pub provider: String,
    pub model: String,
    pub selection_source: String,
    pub tool_name: String,
    pub status: String,
    pub failure_kind: Option<String>,
    pub failure_code: Option<String>,
    pub duration_ms: Option<i64>,
    pub repeat_count: i64,
    pub task_excerpt: String,
    pub arguments_excerpt: String,
    pub result_excerpt: Option<String>,
    pub judge_status: String,
    pub relevance: Option<f64>,
    pub arguments_alignment: Option<f64>,
    pub usefulness: Option<f64>,
    pub judge_model: Option<String>,
    pub rubric_version: Option<i64>,
    pub created_at: String,
}

pub async fn collect(pool: &SqlitePool, since: &str) -> Result<ToolQualityMetrics> {
    let totals = sqlx::query("SELECT COUNT(*) AS calls, COALESCE(SUM(status != 'running'), 0) AS completed, COALESCE(SUM(judge_status = 'evaluated'), 0) AS judged, COALESCE(SUM(repeat_count > 1), 0) AS repeated, COALESCE(SUM(judge_status = 'evaluated' AND relevance < 0.4), 0) AS irrelevant, COALESCE(SUM(judge_status = 'evaluated' AND arguments_alignment < 0.4), 0) AS arguments, COALESCE(SUM(judge_status = 'evaluated' AND usefulness < 0.4), 0) AS unhelpful FROM tool_invocations WHERE julianday(created_at) >= julianday(?1)")
        .bind(since).fetch_one(pool).await?;
    let failures = sqlx::query("SELECT failure_kind AS label, COUNT(*) AS count FROM tool_invocations WHERE julianday(created_at) >= julianday(?1) AND failure_kind IS NOT NULL GROUP BY failure_kind ORDER BY count DESC, failure_kind")
        .bind(since).fetch_all(pool).await?.into_iter()
        .map(|row| LabelCount { label: row.get("label"), count: row.get("count") }).collect();
    let statuses = sqlx::query("SELECT judge_status AS label, COUNT(*) AS count FROM tool_invocations WHERE julianday(created_at) >= julianday(?1) GROUP BY judge_status ORDER BY count DESC, judge_status")
        .bind(since).fetch_all(pool).await?.into_iter()
        .map(|row| LabelCount { label: row.get("label"), count: row.get("count") }).collect();
    let rows = sqlx::query("SELECT * FROM tool_invocations WHERE julianday(created_at) >= julianday(?1) ORDER BY created_at DESC, id DESC LIMIT 20")
        .bind(since).fetch_all(pool).await?;
    let recent_calls = rows
        .into_iter()
        .map(|row| CallQuality {
            id: row.get("id"),
            tool_call_id: row.get("tool_call_id"),
            trace_id: row.get("trace_id"),
            span_id: row.get("span_id"),
            agent_id: row.get("agent_id"),
            provider: row.get("provider"),
            model: row.get("model"),
            selection_source: row.get("selection_source"),
            tool_name: row.get("tool_name"),
            status: row.get("status"),
            failure_kind: row.get("failure_kind"),
            failure_code: row.get("failure_code"),
            duration_ms: row.get("duration_ms"),
            repeat_count: row.get("repeat_count"),
            task_excerpt: row.get("task_excerpt"),
            arguments_excerpt: row.get("arguments_excerpt"),
            result_excerpt: row.get("result_excerpt"),
            judge_status: row.get("judge_status"),
            relevance: row.get("relevance"),
            arguments_alignment: row.get("arguments_alignment"),
            usefulness: row.get("usefulness"),
            judge_model: row.get("judge_model"),
            rubric_version: row.get("rubric_version"),
            created_at: row.get("created_at"),
        })
        .collect();
    Ok(ToolQualityMetrics {
        recorded_calls: totals.get("calls"),
        completed_calls: totals.get("completed"),
        judged_calls: totals.get("judged"),
        repeated_calls: totals.get("repeated"),
        likely_irrelevant: totals.get("irrelevant"),
        likely_argument_mismatch: totals.get("arguments"),
        likely_unhelpful: totals.get("unhelpful"),
        technical_failures: failures,
        judge_statuses: statuses,
        by_tool: groups(pool, since, "tool_name").await?,
        by_source: groups(pool, since, "selection_source").await?,
        by_agent: groups(pool, since, "agent_id").await?,
        recent_calls,
    })
}

async fn groups(pool: &SqlitePool, since: &str, column: &str) -> Result<Vec<QualityGroup>> {
    let query = format!(
        "SELECT {column} AS label, COUNT(*) AS calls, SUM(status = 'failed') AS errors, SUM(status = 'blocked') AS blocked, SUM(judge_status = 'evaluated') AS judged, AVG(relevance) AS relevance, AVG(arguments_alignment) AS arguments, AVG(usefulness) AS usefulness, SUM(judge_status = 'evaluated' AND relevance < 0.4) AS irrelevant, SUM(judge_status = 'evaluated' AND arguments_alignment < 0.4) AS mismatch, SUM(judge_status = 'evaluated' AND usefulness < 0.4) AS unhelpful FROM tool_invocations WHERE julianday(created_at) >= julianday(?1) GROUP BY {column} ORDER BY calls DESC, label"
    );
    Ok(sqlx::query(&query)
        .bind(since)
        .fetch_all(pool)
        .await?
        .into_iter()
        .map(|row| QualityGroup {
            label: row.get("label"),
            calls: row.get("calls"),
            errors: row.get("errors"),
            blocked: row.get("blocked"),
            judged: row.get("judged"),
            avg_relevance: row.get("relevance"),
            avg_arguments_alignment: row.get("arguments"),
            avg_usefulness: row.get("usefulness"),
            likely_irrelevant: row.get("irrelevant"),
            likely_argument_mismatch: row.get("mismatch"),
            likely_unhelpful: row.get("unhelpful"),
        })
        .collect())
}
