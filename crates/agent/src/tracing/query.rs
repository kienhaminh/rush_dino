use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

use rushdino_common::Result;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpanDto {
    pub span_id: String,
    pub trace_id: String,
    pub parent_span_id: Option<String>,
    pub kind: String,
    pub name: String,
    pub status: String,
    pub conversation_id: Option<String>,
    pub workflow_id: Option<String>,
    pub node_attempt_id: Option<String>,
    pub cron_job_id: Option<String>,
    pub project_id: Option<String>,
    pub agent_id: Option<String>,
    pub epoch_id: Option<String>,
    pub failure_class: Option<String>,
    pub attributes: Option<serde_json::Value>,
    pub retention_pin: bool,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub auth_method: Option<String>,
    pub prompt_tokens: Option<i64>,
    pub completion_tokens: Option<i64>,
    pub cache_read_tokens: Option<i64>,
    pub cache_write_tokens: Option<i64>,
    pub cost_micro_usd: Option<i64>,
    pub duration_ms: Option<i64>,
    pub input_excerpt: Option<String>,
    pub output_excerpt: Option<String>,
    pub started_at: String,
    pub ended_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TreeNode {
    pub span: SpanDto,
    pub children: Vec<TreeNode>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceRootDto {
    pub trace_id: String,
    pub root_span_id: String,
    pub kind: String,
    pub name: String,
    pub status: String,
    pub failure_class: Option<String>,
    pub cron_job_id: Option<String>,
    pub conversation_id: Option<String>,
    pub workflow_id: Option<String>,
    pub agent_id: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub cost_micro_usd: i64,
    pub duration_ms: Option<i64>,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub span_count: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkedTraceDto {
    pub trace_id: String,
    pub status: String,
    pub conversation_id: Option<String>,
    pub project_id: Option<String>,
    pub cost_micro_usd: i64,
}

// Runtime lifecycle is durable; trace writes can be lost across approval recovery.
// Project only unfinished request roots and preserve raw tool/attempt evidence.
const RUNTIME_PROJECTION: &str = r#"
WITH projected_spans AS (
    SELECT s.*,
           CASE WHEN r.trace_id IS NULL THEN s.status
                WHEN r.state = 'completed' THEN 'ok' ELSE 'error' END AS effective_status,
           CASE WHEN r.trace_id IS NULL THEN s.ended_at ELSE r.completed_at END AS effective_end,
           CASE WHEN r.trace_id IS NULL THEN s.duration_ms
                ELSE CAST(ROUND((julianday(r.completed_at) - julianday(s.started_at)) * 86400000) AS INTEGER)
           END AS effective_duration
    FROM trace_spans s LEFT JOIN runtime_runs r
      ON r.trace_id = s.trace_id AND r.conversation_id IS s.conversation_id
     AND s.parent_span_id IS NULL AND s.kind = 'request' AND s.status = 'running'
     AND r.kind = 'assistant' AND r.state IN ('completed','failed','aborted')
     AND julianday(r.completed_at) >= julianday(s.started_at)
     AND NOT EXISTS (SELECT 1 FROM runtime_runs other
                     WHERE other.trace_id = r.trace_id AND other.id <> r.id)
)
"#;

pub async fn linked_traces(pool: &SqlitePool, trace_id: &str) -> Result<Vec<LinkedTraceDto>> {
    let rows = sqlx::query(&format!("{RUNTIME_PROJECTION} {}",
        "SELECT r.trace_id, r.effective_status AS status, r.conversation_id, r.project_id, \
           (SELECT COALESCE(SUM(s.cost_micro_usd), 0) FROM trace_spans s WHERE s.trace_id = r.trace_id) AS cost_micro_usd \
         FROM projected_spans r WHERE r.parent_span_id IS NULL AND r.trace_id <> ?1 \
           AND CASE WHEN json_valid(r.attributes_json) THEN json_extract(r.attributes_json, '$.origin_trace_id') END = ?1 \
         ORDER BY r.started_at ASC, r.span_id ASC",
    ))
    .bind(trace_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|row| LinkedTraceDto {
            trace_id: row.get("trace_id"),
            status: row.get("status"),
            conversation_id: row.get("conversation_id"),
            project_id: row.get("project_id"),
            cost_micro_usd: row.get("cost_micro_usd"),
        })
        .collect())
}

#[derive(Debug, Default)]
pub struct TraceListFilter {
    pub status: Option<String>,
    pub conversation_id: Option<String>,
    pub workflow_id: Option<String>,
    pub agent_id: Option<String>,
    pub cron_job_id: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub limit: i64,
    pub offset: i64,
}

fn map_span(row: &sqlx::sqlite::SqliteRow) -> SpanDto {
    let attributes_json: Option<String> = row.get("attributes_json");
    SpanDto {
        span_id: row.get("span_id"),
        trace_id: row.get("trace_id"),
        parent_span_id: row.get("parent_span_id"),
        kind: row.get("kind"),
        name: row.get("name"),
        status: row.get("status"),
        conversation_id: row.get("conversation_id"),
        workflow_id: row.get("workflow_id"),
        node_attempt_id: row.get("node_attempt_id"),
        cron_job_id: row.get("cron_job_id"),
        project_id: row.get("project_id"),
        agent_id: row.get("agent_id"),
        epoch_id: row.get("epoch_id"),
        failure_class: row.get("failure_class"),
        attributes: attributes_json
            .as_deref()
            .and_then(|raw| serde_json::from_str(raw).ok()),
        retention_pin: row.get::<i64, _>("retention_pin") != 0,
        provider: row.get("provider"),
        model: row.get("model"),
        auth_method: row.get("auth_method"),
        prompt_tokens: row.get("prompt_tokens"),
        completion_tokens: row.get("completion_tokens"),
        cache_read_tokens: row.get("cache_read_tokens"),
        cache_write_tokens: row.get("cache_write_tokens"),
        cost_micro_usd: row.get("cost_micro_usd"),
        duration_ms: row.get("duration_ms"),
        input_excerpt: row.get("input_excerpt"),
        output_excerpt: row.get("output_excerpt"),
        started_at: row.get("started_at"),
        ended_at: row.get("ended_at"),
    }
}

pub async fn list_roots(
    pool: &SqlitePool,
    filter: &TraceListFilter,
) -> Result<(Vec<TraceRootDto>, i64)> {
    let limit = filter.limit.clamp(1, 200);
    let offset = filter.offset.max(0);
    let rows = sqlx::query(&format!("{RUNTIME_PROJECTION} {}",
        "SELECT \
           r.trace_id AS trace_id, r.span_id AS root_span_id, r.kind AS kind, r.name AS name, \
           r.effective_status AS status, r.failure_class AS failure_class, r.cron_job_id AS cron_job_id, \
           r.conversation_id AS conversation_id, r.workflow_id AS workflow_id, r.agent_id AS agent_id, \
           r.provider AS provider, r.model AS model, r.effective_duration AS duration_ms, \
           r.started_at AS started_at, r.effective_end AS ended_at, \
           (SELECT COUNT(*) FROM trace_spans s WHERE s.trace_id = r.trace_id) AS span_count, \
           (SELECT COALESCE(SUM(s.prompt_tokens), 0) FROM trace_spans s WHERE s.trace_id = r.trace_id) AS prompt_tokens, \
           (SELECT COALESCE(SUM(s.completion_tokens), 0) FROM trace_spans s WHERE s.trace_id = r.trace_id) AS completion_tokens, \
           (SELECT COALESCE(SUM(s.cache_read_tokens), 0) FROM trace_spans s WHERE s.trace_id = r.trace_id) AS cache_read_tokens, \
           (SELECT COALESCE(SUM(s.cache_write_tokens), 0) FROM trace_spans s WHERE s.trace_id = r.trace_id) AS cache_write_tokens, \
           (SELECT COALESCE(SUM(s.cost_micro_usd), 0) FROM trace_spans s WHERE s.trace_id = r.trace_id) AS cost_micro_usd \
         FROM projected_spans r \
         WHERE r.parent_span_id IS NULL \
           AND (?1 IS NULL OR r.effective_status = ?1) \
           AND (?2 IS NULL OR r.conversation_id = ?2) \
           AND (?3 IS NULL OR r.workflow_id = ?3) \
           AND (?4 IS NULL OR r.agent_id = ?4) \
           AND (?5 IS NULL OR r.started_at >= ?5) \
           AND (?6 IS NULL OR r.started_at < ?6) \
           AND (?9 IS NULL OR r.cron_job_id = ?9) \
         ORDER BY r.created_at DESC, r.span_id DESC \
         LIMIT ?7 OFFSET ?8",
    ))
    .bind(filter.status.as_deref())
    .bind(filter.conversation_id.as_deref())
    .bind(filter.workflow_id.as_deref())
    .bind(filter.agent_id.as_deref())
    .bind(filter.from.as_deref())
    .bind(filter.to.as_deref())
    .bind(limit)
    .bind(offset)
    .bind(filter.cron_job_id.as_deref())
    .fetch_all(pool)
    .await?;
    let total: i64 = sqlx::query_scalar(&format!(
        "{RUNTIME_PROJECTION} {}",
        "SELECT COUNT(*) FROM projected_spans r \
         WHERE r.parent_span_id IS NULL \
           AND (?1 IS NULL OR r.effective_status = ?1) \
           AND (?2 IS NULL OR r.conversation_id = ?2) \
           AND (?3 IS NULL OR r.workflow_id = ?3) \
           AND (?4 IS NULL OR r.agent_id = ?4) \
           AND (?5 IS NULL OR r.started_at >= ?5) \
           AND (?6 IS NULL OR r.started_at < ?6) \
           AND (?7 IS NULL OR r.cron_job_id = ?7)",
    ))
    .bind(filter.status.as_deref())
    .bind(filter.conversation_id.as_deref())
    .bind(filter.workflow_id.as_deref())
    .bind(filter.agent_id.as_deref())
    .bind(filter.from.as_deref())
    .bind(filter.to.as_deref())
    .bind(filter.cron_job_id.as_deref())
    .fetch_one(pool)
    .await?;
    let items = rows
        .iter()
        .map(|row| TraceRootDto {
            trace_id: row.get("trace_id"),
            root_span_id: row.get("root_span_id"),
            kind: row.get("kind"),
            name: row.get("name"),
            status: row.get("status"),
            failure_class: row.get("failure_class"),
            cron_job_id: row.get("cron_job_id"),
            conversation_id: row.get("conversation_id"),
            workflow_id: row.get("workflow_id"),
            agent_id: row.get("agent_id"),
            provider: row.get("provider"),
            model: row.get("model"),
            prompt_tokens: row.get("prompt_tokens"),
            completion_tokens: row.get("completion_tokens"),
            cache_read_tokens: row.get("cache_read_tokens"),
            cache_write_tokens: row.get("cache_write_tokens"),
            cost_micro_usd: row.get("cost_micro_usd"),
            duration_ms: row.get("duration_ms"),
            started_at: row.get("started_at"),
            ended_at: row.get("ended_at"),
            span_count: row.get("span_count"),
        })
        .collect();
    Ok((items, total))
}

pub async fn get_spans(pool: &SqlitePool, trace_id: &str) -> Result<Vec<SpanDto>> {
    let rows = sqlx::query(&format!("{RUNTIME_PROJECTION} {}",
        "SELECT span_id, trace_id, parent_span_id, kind, name, effective_status AS status, conversation_id, workflow_id, \
                node_attempt_id, cron_job_id, project_id, agent_id, epoch_id, failure_class, \
                attributes_json, retention_pin, provider, model, auth_method, prompt_tokens, \
                completion_tokens, cache_read_tokens, cache_write_tokens, cost_micro_usd, \
                effective_duration AS duration_ms, input_excerpt, output_excerpt, started_at, effective_end AS ended_at \
         FROM projected_spans WHERE trace_id = ?1 ORDER BY started_at ASC, span_id ASC",
    ))
    .bind(trace_id)
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().map(map_span).collect())
}

pub fn build_tree(spans: Vec<SpanDto>) -> Option<TreeNode> {
    use std::collections::HashMap;
    let mut by_parent: HashMap<Option<String>, Vec<SpanDto>> = HashMap::new();
    for span in spans {
        by_parent
            .entry(span.parent_span_id.clone())
            .or_default()
            .push(span);
    }
    fn node(
        span: SpanDto,
        by_parent: &mut std::collections::HashMap<Option<String>, Vec<SpanDto>>,
    ) -> TreeNode {
        let children = by_parent
            .remove(&Some(span.span_id.clone()))
            .unwrap_or_default()
            .into_iter()
            .map(|child| node(child, by_parent))
            .collect();
        TreeNode { span, children }
    }
    let mut roots = by_parent.remove(&None).unwrap_or_default();
    if roots.is_empty() {
        return None;
    }
    roots.sort_by(|a, b| a.started_at.cmp(&b.started_at));
    let first = roots.remove(0);
    let mut root = node(first, &mut by_parent);
    for extra in roots {
        root.children.push(node(extra, &mut by_parent));
    }
    Some(root)
}

#[cfg(test)]
#[path = "query_tests.rs"]
mod tests;
