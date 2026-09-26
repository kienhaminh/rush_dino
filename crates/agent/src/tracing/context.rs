use std::sync::Arc;
use std::time::Instant;

use chrono::Utc;
use uuid::Uuid;

use rushdino_providers::types::Usage;

use super::{
    cost::estimate_cost_micro_usd,
    store::TraceStore,
    types::{SpanKind, SpanRecord, SpanStatus},
};

pub struct TraceContext {
    pub trace_id: String,
    pub root_span_id: String,
    pub store: Arc<TraceStore>,
    pub conversation_id: Option<String>,
    pub provider: String,
    pub model: String,
    pub auth_method: String,
    pub plan_id: Option<String>,
    pub node_attempt_id: Option<String>,
    pub cron_job_id: Option<String>,
    pub project_id: Option<String>,
    pub agent_id: Option<String>,
    pub epoch_id: Option<String>,
    started: Instant,
}

impl TraceContext {
    pub fn new(
        store: Arc<TraceStore>,
        trace_id: impl Into<String>,
        conversation_id: Option<String>,
        provider: impl Into<String>,
        model: impl Into<String>,
        auth_method: impl Into<String>,
        input_excerpt: Option<&str>,
    ) -> Arc<Self> {
        let trace_id = trace_id.into();
        let root_span_id = Uuid::new_v4().to_string();
        let started_at = Utc::now().to_rfc3339();
        let ctx = Arc::new(Self {
            trace_id: trace_id.clone(),
            root_span_id: root_span_id.clone(),
            store,
            conversation_id: conversation_id.clone(),
            provider: provider.into(),
            model: model.into(),
            auth_method: auth_method.into(),
            plan_id: None,
            node_attempt_id: None,
            cron_job_id: None,
            project_id: None,
            agent_id: None,
            epoch_id: None,
            started: Instant::now(),
        });
        let input_excerpt = input_excerpt.map(|t| ctx.store.redact(t));
        ctx.store.record(SpanRecord {
            span_id: root_span_id,
            trace_id,
            parent_span_id: None,
            kind: SpanKind::Request,
            name: "request".to_owned(),
            status: SpanStatus::Running,
            conversation_id,
            plan_id: None,
            node_attempt_id: None,
            cron_job_id: None,
            project_id: None,
            agent_id: None,
            epoch_id: None,
            failure_class: None,
            attributes_json: None,
            retention_pin: false,
            provider: Some(ctx.provider.clone()),
            model: Some(ctx.model.clone()),
            auth_method: Some(ctx.auth_method.clone()),
            prompt_tokens: None,
            completion_tokens: None,
            cache_read_tokens: None,
            cache_write_tokens: None,
            cost_micro_usd: None,
            duration_ms: None,
            input_excerpt,
            output_excerpt: None,
            started_at,
            ended_at: None,
        });
        ctx
    }

    pub fn record_llm_call(
        &self,
        request_excerpt: &str,
        response_excerpt: &str,
        usage: &Usage,
        duration_ms: i64,
        status: SpanStatus,
    ) {
        let cost = estimate_cost_micro_usd(&self.provider, &self.model, usage);
        let now = Utc::now().to_rfc3339();
        self.store.record(SpanRecord {
            span_id: Uuid::new_v4().to_string(),
            trace_id: self.trace_id.clone(),
            parent_span_id: Some(self.root_span_id.clone()),
            kind: SpanKind::LlmCall,
            name: "llm_call".to_owned(),
            status,
            conversation_id: self.conversation_id.clone(),
            plan_id: self.plan_id.clone(),
            node_attempt_id: self.node_attempt_id.clone(),
            cron_job_id: self.cron_job_id.clone(),
            project_id: self.project_id.clone(),
            agent_id: self.agent_id.clone(),
            epoch_id: self.epoch_id.clone(),
            failure_class: None,
            attributes_json: None,
            retention_pin: false,
            provider: Some(self.provider.clone()),
            model: Some(self.model.clone()),
            auth_method: Some(self.auth_method.clone()),
            prompt_tokens: Some(i64::from(usage.prompt_tokens)),
            completion_tokens: Some(i64::from(usage.completion_tokens)),
            cache_read_tokens: usage.cache_read_tokens.map(i64::from),
            cache_write_tokens: usage.cache_write_tokens.map(i64::from),
            cost_micro_usd: Some(cost),
            duration_ms: Some(duration_ms),
            input_excerpt: Some(request_excerpt.to_owned()),
            output_excerpt: Some(response_excerpt.to_owned()),
            started_at: now.clone(),
            ended_at: Some(now),
        });
    }

    pub fn record_tool_call(
        &self,
        tool_name: &str,
        args_excerpt: &str,
        result_excerpt: &str,
        duration_ms: i64,
        is_error: bool,
    ) {
        let now = Utc::now().to_rfc3339();
        self.store.record(SpanRecord {
            span_id: Uuid::new_v4().to_string(),
            trace_id: self.trace_id.clone(),
            parent_span_id: Some(self.root_span_id.clone()),
            kind: SpanKind::ToolCall,
            name: tool_name.to_owned(),
            status: if is_error {
                SpanStatus::Error
            } else {
                SpanStatus::Ok
            },
            conversation_id: self.conversation_id.clone(),
            plan_id: self.plan_id.clone(),
            node_attempt_id: self.node_attempt_id.clone(),
            cron_job_id: self.cron_job_id.clone(),
            project_id: self.project_id.clone(),
            agent_id: self.agent_id.clone(),
            epoch_id: self.epoch_id.clone(),
            failure_class: None,
            attributes_json: None,
            retention_pin: false,
            provider: None,
            model: None,
            auth_method: None,
            prompt_tokens: None,
            completion_tokens: None,
            cache_read_tokens: None,
            cache_write_tokens: None,
            cost_micro_usd: None,
            duration_ms: Some(duration_ms),
            input_excerpt: Some(args_excerpt.to_owned()),
            output_excerpt: Some(result_excerpt.to_owned()),
            started_at: now.clone(),
            ended_at: Some(now),
        });
    }

    pub fn finish_ok(&self, output_excerpt: Option<&str>) {
        let elapsed = self.started.elapsed().as_millis() as i64;
        self.store.finish_with_duration(
            &self.root_span_id,
            SpanStatus::Ok,
            output_excerpt,
            elapsed,
        );
    }

    pub fn finish_error(&self, output_excerpt: Option<&str>) {
        let elapsed = self.started.elapsed().as_millis() as i64;
        self.store.finish_with_duration(
            &self.root_span_id,
            SpanStatus::Error,
            output_excerpt,
            elapsed,
        );
    }
}

pub fn excerpt_of_messages(
    messages: &[rushdino_common::models::Message],
    max_chars: usize,
) -> String {
    let mut out = String::new();
    for message in messages.iter().rev().take(4) {
        let role = match message.role {
            rushdino_common::models::Role::System => "system",
            rushdino_common::models::Role::User => "user",
            rushdino_common::models::Role::Assistant => "assistant",
            rushdino_common::models::Role::Tool => "tool",
        };
        let snippet: String = message.content.chars().take(800).collect();
        let line = format!("{role}: {snippet}\n");
        if out.len() + line.len() > max_chars {
            break;
        }
        out.insert_str(0, &line);
    }
    out
}
