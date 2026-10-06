//! `control` Spans: pauses, cap hits and kill-switch changes, with their reason.
use chrono::Utc;
use serde_json::{json, Value};
use sqlx::{Sqlite, SqlitePool};
use uuid::Uuid;

use rushdino_common::Result;

use super::{
    context::Attribution,
    store::insert_span,
    types::{SpanKind, SpanRecord, SpanStatus},
};

pub struct ControlSpan<'a> {
    pub name: &'a str,
    pub reason: &'a str,
    /// `(trace_id, span_id)` to nest under; a new trace otherwise.
    pub parent: Option<(String, String)>,
    pub attribution: Attribution,
    pub attributes: Value,
}

/// Writes the span directly, so it commits with the caller's transaction.
pub async fn record<'e, E>(executor: E, span: ControlSpan<'_>) -> Result<()>
where
    E: sqlx::Executor<'e, Database = Sqlite>,
{
    let mut attributes = match span.attributes {
        Value::Object(map) => map,
        _ => Default::default(),
    };
    attributes.insert("reason".into(), json!(span.reason));
    let (trace_id, parent_span_id) = match span.parent {
        Some((trace_id, span_id)) => (trace_id, Some(span_id)),
        None => (Uuid::new_v4().to_string(), None),
    };
    let now = Utc::now().to_rfc3339();
    let attribution = span.attribution;
    let record = SpanRecord {
        span_id: Uuid::new_v4().to_string(),
        trace_id,
        parent_span_id,
        kind: SpanKind::Control,
        name: span.name.to_owned(),
        status: SpanStatus::Ok,
        conversation_id: attribution.conversation_id,
        workflow_id: attribution.workflow_id,
        node_attempt_id: attribution.node_attempt_id,
        cron_job_id: attribution.cron_job_id,
        project_id: attribution.project_id,
        agent_id: attribution.agent_id,
        epoch_id: attribution.epoch_id,
        failure_class: None,
        attributes_json: Some(Value::Object(attributes).to_string()),
        retention_pin: false,
        provider: None,
        model: None,
        auth_method: None,
        prompt_tokens: None,
        completion_tokens: None,
        cache_read_tokens: None,
        cache_write_tokens: None,
        cost_micro_usd: None,
        duration_ms: Some(0),
        input_excerpt: None,
        output_excerpt: Some(span.reason.to_owned()),
        started_at: now.clone(),
        ended_at: Some(now),
    };
    insert_span(executor, &record).await
}

/// Records outside a transaction; a failed write is logged, not returned.
pub async fn record_logged(pool: &SqlitePool, span: ControlSpan<'_>) {
    let name = span.name.to_owned();
    if let Err(error) = record(pool, span).await {
        tracing::warn!(name, %error, "control span write failed");
    }
}
