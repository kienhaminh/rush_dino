use std::{cmp::Reverse, collections::HashMap};

use rushdino_common::Result;
use serde::Serialize;
use sqlx::{Row, SqliteConnection};

use super::{LabelCount, Window, JUDGE_LOW_THRESHOLD};

#[derive(Debug, Clone, Serialize)]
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
    pub by_bot: Vec<QualityGroup>,
    pub recent_calls: Vec<CallQuality>,
}

#[derive(Debug, Clone, Serialize)]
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

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallQuality {
    pub id: String,
    pub tool_call_id: String,
    pub trace_id: Option<String>,
    pub span_id: Option<String>,
    pub bot_id: String,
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

#[derive(Default)]
struct GroupAccumulator {
    calls: i64,
    errors: i64,
    blocked: i64,
    judged: i64,
    rel_sum: f64,
    rel_cnt: i64,
    arg_sum: f64,
    arg_cnt: i64,
    use_sum: f64,
    use_cnt: i64,
    likely_irrelevant: i64,
    likely_argument_mismatch: i64,
    likely_unhelpful: i64,
}

impl GroupAccumulator {
    fn add_row(&mut self, row: &GroupRow) {
        self.calls += row.calls;
        self.errors += row.errors;
        self.blocked += row.blocked;
        self.judged += row.judged;
        self.rel_sum += row.rel_sum;
        self.rel_cnt += row.rel_cnt;
        self.arg_sum += row.arg_sum;
        self.arg_cnt += row.arg_cnt;
        self.use_sum += row.use_sum;
        self.use_cnt += row.use_cnt;
        self.likely_irrelevant += row.irrelevant;
        self.likely_argument_mismatch += row.mismatch;
        self.likely_unhelpful += row.unhelpful;
    }

    fn into_group(self, label: String) -> QualityGroup {
        QualityGroup {
            label,
            calls: self.calls,
            errors: self.errors,
            blocked: self.blocked,
            judged: self.judged,
            avg_relevance: (self.rel_cnt > 0).then(|| self.rel_sum / self.rel_cnt as f64),
            avg_arguments_alignment: (self.arg_cnt > 0).then(|| self.arg_sum / self.arg_cnt as f64),
            avg_usefulness: (self.use_cnt > 0).then(|| self.use_sum / self.use_cnt as f64),
            likely_irrelevant: self.likely_irrelevant,
            likely_argument_mismatch: self.likely_argument_mismatch,
            likely_unhelpful: self.likely_unhelpful,
        }
    }
}

struct GroupRow {
    tool_name: String,
    selection_source: String,
    agent_id: String,
    calls: i64,
    errors: i64,
    blocked: i64,
    judged: i64,
    rel_sum: f64,
    rel_cnt: i64,
    arg_sum: f64,
    arg_cnt: i64,
    use_sum: f64,
    use_cnt: i64,
    irrelevant: i64,
    mismatch: i64,
    unhelpful: i64,
}

fn finalize_groups(map: HashMap<String, GroupAccumulator>) -> Vec<QualityGroup> {
    let mut items: Vec<QualityGroup> = map
        .into_iter()
        .map(|(label, acc)| acc.into_group(label))
        .collect();
    items.sort_by(|a, b| {
        Reverse(a.calls)
            .cmp(&Reverse(b.calls))
            .then_with(|| a.label.cmp(&b.label))
    });
    items
}

pub(crate) async fn collect(
    conn: &mut SqliteConnection,
    window: &Window,
) -> Result<ToolQualityMetrics> {
    let since = &window.since;
    let until_exclusive = &window.until_exclusive;

    let totals = sqlx::query(
        "SELECT COUNT(*) AS calls, \
                COALESCE(SUM(status != 'running'), 0) AS completed, \
                COALESCE(SUM(judge_status = 'evaluated'), 0) AS judged, \
                COALESCE(SUM(repeat_count > 1), 0) AS repeated, \
                COALESCE(SUM(judge_status = 'evaluated' AND relevance < ?3), 0) AS irrelevant, \
                COALESCE(SUM(judge_status = 'evaluated' AND arguments_alignment < ?3), 0) AS arguments, \
                COALESCE(SUM(judge_status = 'evaluated' AND usefulness < ?3), 0) AS unhelpful \
         FROM tool_invocations \
         WHERE created_at >= ?1 AND created_at < ?2",
    )
    .bind(since)
    .bind(until_exclusive)
    .bind(JUDGE_LOW_THRESHOLD)
    .fetch_one(&mut *conn)
    .await?;

    let failure_rows = sqlx::query(
        "SELECT failure_kind AS label, COUNT(*) AS count \
         FROM tool_invocations \
         WHERE created_at >= ?1 AND created_at < ?2 AND failure_kind IS NOT NULL \
         GROUP BY failure_kind \
         ORDER BY count DESC, failure_kind",
    )
    .bind(since)
    .bind(until_exclusive)
    .fetch_all(&mut *conn)
    .await?;

    let status_rows = sqlx::query(
        "SELECT judge_status AS label, COUNT(*) AS count \
         FROM tool_invocations \
         WHERE created_at >= ?1 AND created_at < ?2 \
         GROUP BY judge_status \
         ORDER BY count DESC, judge_status",
    )
    .bind(since)
    .bind(until_exclusive)
    .fetch_all(&mut *conn)
    .await?;

    let recent_rows = sqlx::query(
        "SELECT * FROM tool_invocations \
         WHERE created_at >= ?1 AND created_at < ?2 \
         ORDER BY created_at DESC, id DESC LIMIT 20",
    )
    .bind(since)
    .bind(until_exclusive)
    .fetch_all(&mut *conn)
    .await?;

    let grouped_rows = sqlx::query(
        "SELECT tool_name, selection_source, agent_id, \
                COUNT(*) AS calls, \
                COALESCE(SUM(status = 'failed'), 0) AS errors, \
                COALESCE(SUM(status = 'blocked'), 0) AS blocked, \
                COALESCE(SUM(judge_status = 'evaluated'), 0) AS judged, \
                COALESCE(SUM(relevance), 0.0) AS rel_sum, \
                COUNT(relevance) AS rel_cnt, \
                COALESCE(SUM(arguments_alignment), 0.0) AS arg_sum, \
                COUNT(arguments_alignment) AS arg_cnt, \
                COALESCE(SUM(usefulness), 0.0) AS use_sum, \
                COUNT(usefulness) AS use_cnt, \
                COALESCE(SUM(judge_status = 'evaluated' AND relevance < ?3), 0) AS irrelevant, \
                COALESCE(SUM(judge_status = 'evaluated' AND arguments_alignment < ?3), 0) AS mismatch, \
                COALESCE(SUM(judge_status = 'evaluated' AND usefulness < ?3), 0) AS unhelpful \
         FROM tool_invocations \
         WHERE created_at >= ?1 AND created_at < ?2 \
         GROUP BY tool_name, selection_source, agent_id",
    )
    .bind(since)
    .bind(until_exclusive)
    .bind(JUDGE_LOW_THRESHOLD)
    .fetch_all(&mut *conn)
    .await?;

    let technical_failures = failure_rows
        .into_iter()
        .map(|row| LabelCount {
            label: row.get("label"),
            count: row.get("count"),
        })
        .collect();
    let judge_statuses = status_rows
        .into_iter()
        .map(|row| LabelCount {
            label: row.get("label"),
            count: row.get("count"),
        })
        .collect();
    let recent_calls = recent_rows
        .into_iter()
        .map(|row| CallQuality {
            id: row.get("id"),
            tool_call_id: row.get("tool_call_id"),
            trace_id: row.get("trace_id"),
            span_id: row.get("span_id"),
            bot_id: row.get("agent_id"),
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

    let mut by_tool: HashMap<String, GroupAccumulator> = HashMap::new();
    let mut by_source: HashMap<String, GroupAccumulator> = HashMap::new();
    let mut by_agent: HashMap<String, GroupAccumulator> = HashMap::new();
    for row in grouped_rows {
        let entry = GroupRow {
            tool_name: row.get("tool_name"),
            selection_source: row.get("selection_source"),
            agent_id: row.get("agent_id"),
            calls: row.get("calls"),
            errors: row.get("errors"),
            blocked: row.get("blocked"),
            judged: row.get("judged"),
            rel_sum: row.get("rel_sum"),
            rel_cnt: row.get("rel_cnt"),
            arg_sum: row.get("arg_sum"),
            arg_cnt: row.get("arg_cnt"),
            use_sum: row.get("use_sum"),
            use_cnt: row.get("use_cnt"),
            irrelevant: row.get("irrelevant"),
            mismatch: row.get("mismatch"),
            unhelpful: row.get("unhelpful"),
        };
        by_tool
            .entry(entry.tool_name.clone())
            .or_default()
            .add_row(&entry);
        by_source
            .entry(entry.selection_source.clone())
            .or_default()
            .add_row(&entry);
        by_agent
            .entry(entry.agent_id.clone())
            .or_default()
            .add_row(&entry);
    }

    Ok(ToolQualityMetrics {
        recorded_calls: totals.get("calls"),
        completed_calls: totals.get("completed"),
        judged_calls: totals.get("judged"),
        repeated_calls: totals.get("repeated"),
        likely_irrelevant: totals.get("irrelevant"),
        likely_argument_mismatch: totals.get("arguments"),
        likely_unhelpful: totals.get("unhelpful"),
        technical_failures,
        judge_statuses,
        by_tool: finalize_groups(by_tool),
        by_source: finalize_groups(by_source),
        by_bot: finalize_groups(by_agent),
        recent_calls,
    })
}
