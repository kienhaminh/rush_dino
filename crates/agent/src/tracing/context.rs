use std::sync::{Arc, Mutex};
use std::time::Instant;

use chrono::Utc;
use uuid::Uuid;

use rushdino_providers::types::Usage;

use super::{
    cost::estimate_cost_micro_usd,
    failure::classify,
    hooks::LlmCall,
    store::{SpanFinish, TraceStore},
    types::{FailureClass, SpanKind, SpanRecord, SpanStatus},
};

#[derive(Debug, Clone, Default)]
pub struct Attribution {
    pub conversation_id: Option<String>,
    pub workflow_id: Option<String>,
    pub node_attempt_id: Option<String>,
    pub cron_job_id: Option<String>,
    pub project_id: Option<String>,
    pub agent_id: Option<String>,
    pub epoch_id: Option<String>,
    pub trial: Option<TrialIds>,
}

/// Stamped as attributes on every Span of a Trial.
#[derive(Debug, Clone)]
pub struct TrialIds {
    pub experiment_id: String,
    pub trial_id: String,
}

impl TrialIds {
    fn stamp(&self, span: &mut SpanRecord) {
        let mut attributes = span
            .attributes_json
            .as_deref()
            .and_then(|json| serde_json::from_str::<serde_json::Value>(json).ok())
            .filter(serde_json::Value::is_object)
            .unwrap_or_else(|| serde_json::json!({}));
        attributes["experiment_id"] = self.experiment_id.clone().into();
        attributes["trial_id"] = self.trial_id.clone().into();
        span.attributes_json = Some(attributes.to_string());
    }
}

impl Attribution {
    fn overlay(&self, other: Attribution) -> Attribution {
        Attribution {
            conversation_id: other.conversation_id.or(self.conversation_id.clone()),
            workflow_id: other.workflow_id.or(self.workflow_id.clone()),
            node_attempt_id: other.node_attempt_id.or(self.node_attempt_id.clone()),
            cron_job_id: other.cron_job_id.or(self.cron_job_id.clone()),
            project_id: other.project_id.or(self.project_id.clone()),
            agent_id: other.agent_id.or(self.agent_id.clone()),
            epoch_id: other.epoch_id.or(self.epoch_id.clone()),
            trial: other.trial.or(self.trial.clone()),
        }
    }
}

pub struct SpanStart<'a> {
    pub kind: SpanKind,
    pub name: &'a str,
    pub span_id: Option<String>,
    pub input_excerpt: Option<&'a str>,
    pub attributes: Option<serde_json::Value>,
    pub attribution: Attribution,
}

impl<'a> SpanStart<'a> {
    pub fn new(kind: SpanKind, name: &'a str) -> Self {
        Self {
            kind,
            name,
            span_id: None,
            input_excerpt: None,
            attributes: None,
            attribution: Attribution::default(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ModelIdentity {
    pub provider: String,
    pub model: String,
    pub auth_method: String,
}

/// Timing of one provider call; missing TTFT is not a zero-duration measurement.
pub struct LlmTiming {
    pub duration_ms: i64,
    pub ttft_ms: Option<i64>,
}

/// Handle to one open span; children and LLM/tool calls attach under it.
pub struct TraceContext {
    pub trace_id: String,
    pub span_id: String,
    pub kind: SpanKind,
    pub store: Arc<TraceStore>,
    pub provider: String,
    pub model: String,
    pub auth_method: String,
    pub attribution: Attribution,
    parent: Option<Arc<TraceContext>>,
    started: Instant,
    failed_child: Mutex<Option<(String, Option<FailureClass>)>>,
    attributes: Mutex<serde_json::Map<String, serde_json::Value>>,
    epoch_id: Mutex<Option<String>>,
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
        Self::root(
            store,
            trace_id,
            ModelIdentity {
                provider: provider.into(),
                model: model.into(),
                auth_method: auth_method.into(),
            },
            SpanStart {
                input_excerpt,
                attribution: Attribution {
                    conversation_id,
                    ..Default::default()
                },
                ..SpanStart::new(SpanKind::Request, "request")
            },
        )
    }

    pub fn root(
        store: Arc<TraceStore>,
        trace_id: impl Into<String>,
        identity: ModelIdentity,
        start: SpanStart<'_>,
    ) -> Arc<Self> {
        Self::open(
            store,
            trace_id.into(),
            None,
            identity,
            Attribution::default(),
            start,
        )
    }

    /// Handle to a span recorded earlier, e.g. a Workflow run that outlives one dispatch.
    pub fn attach(
        store: Arc<TraceStore>,
        trace_id: impl Into<String>,
        span_id: impl Into<String>,
        kind: SpanKind,
        identity: ModelIdentity,
        attribution: Attribution,
    ) -> Arc<Self> {
        Arc::new(Self {
            trace_id: trace_id.into(),
            span_id: span_id.into(),
            kind,
            store,
            provider: identity.provider,
            model: identity.model,
            auth_method: identity.auth_method,
            parent: None,
            started: Instant::now(),
            failed_child: Mutex::new(None),
            attributes: Mutex::default(),
            epoch_id: Mutex::new(attribution.epoch_id.clone()),
            attribution,
        })
    }

    pub fn child(self: &Arc<Self>, start: SpanStart<'_>) -> Arc<Self> {
        self.child_with_identity(self.identity(), start)
    }

    pub(crate) fn child_with_identity(
        self: &Arc<Self>,
        identity: ModelIdentity,
        start: SpanStart<'_>,
    ) -> Arc<Self> {
        Self::open(
            self.store.clone(),
            self.trace_id.clone(),
            Some(self.clone()),
            identity,
            self.attribution.clone(),
            start,
        )
    }

    /// The Epoch this span's prompts come from; its later LLM calls record it.
    /// Child spans build their own prompts and bind their own Epoch.
    pub fn bind_epoch(&self, epoch_id: &str) {
        if let Ok(mut slot) = self.epoch_id.lock() {
            *slot = Some(epoch_id.to_owned());
        }
    }

    fn epoch(&self) -> Option<String> {
        self.epoch_id.lock().ok().and_then(|slot| slot.clone())
    }

    fn current_attribution(&self) -> Attribution {
        Attribution {
            epoch_id: self.epoch(),
            ..self.attribution.clone()
        }
    }

    fn identity(&self) -> ModelIdentity {
        ModelIdentity {
            provider: self.provider.clone(),
            model: self.model.clone(),
            auth_method: self.auth_method.clone(),
        }
    }

    fn open(
        store: Arc<TraceStore>,
        trace_id: String,
        parent: Option<Arc<TraceContext>>,
        identity: ModelIdentity,
        inherited: Attribution,
        start: SpanStart<'_>,
    ) -> Arc<Self> {
        let span_id = start.span_id.unwrap_or_else(|| Uuid::new_v4().to_string());
        let attribution = inherited.overlay(start.attribution);
        let kind = start.kind;
        let mut record = SpanRecord {
            span_id: span_id.clone(),
            trace_id: trace_id.clone(),
            parent_span_id: parent.as_ref().map(|p| p.span_id.clone()),
            kind: kind.clone(),
            name: start.name.to_owned(),
            status: SpanStatus::Running,
            conversation_id: attribution.conversation_id.clone(),
            workflow_id: attribution.workflow_id.clone(),
            node_attempt_id: attribution.node_attempt_id.clone(),
            cron_job_id: attribution.cron_job_id.clone(),
            project_id: attribution.project_id.clone(),
            agent_id: attribution.agent_id.clone(),
            epoch_id: attribution.epoch_id.clone(),
            failure_class: None,
            attributes_json: start.attributes.map(|a| a.to_string()),
            retention_pin: false,
            provider: Some(identity.provider.clone()).filter(|p| !p.is_empty()),
            model: Some(identity.model.clone()).filter(|m| !m.is_empty()),
            auth_method: Some(identity.auth_method.clone()).filter(|a| !a.is_empty()),
            prompt_tokens: None,
            completion_tokens: None,
            cache_read_tokens: None,
            cache_write_tokens: None,
            cost_micro_usd: None,
            duration_ms: None,
            input_excerpt: start.input_excerpt.map(str::to_owned),
            output_excerpt: None,
            started_at: Utc::now().to_rfc3339(),
            ended_at: None,
        };
        if let Some(trial) = &attribution.trial {
            trial.stamp(&mut record);
        }
        store.record(record);
        Arc::new(Self {
            trace_id,
            span_id,
            kind,
            store,
            provider: identity.provider,
            model: identity.model,
            auth_method: identity.auth_method,
            parent,
            started: Instant::now(),
            failed_child: Mutex::new(None),
            attributes: Mutex::default(),
            epoch_id: Mutex::new(attribution.epoch_id.clone()),
            attribution,
        })
    }

    fn leaf(&self, kind: SpanKind, name: &str, status: SpanStatus) -> SpanRecord {
        let now = Utc::now().to_rfc3339();
        let attribution = self.current_attribution();
        SpanRecord {
            span_id: Uuid::new_v4().to_string(),
            trace_id: self.trace_id.clone(),
            parent_span_id: Some(self.span_id.clone()),
            kind,
            name: name.to_owned(),
            status,
            conversation_id: attribution.conversation_id,
            workflow_id: attribution.workflow_id,
            node_attempt_id: attribution.node_attempt_id,
            cron_job_id: attribution.cron_job_id,
            project_id: attribution.project_id,
            agent_id: attribution.agent_id,
            epoch_id: attribution.epoch_id,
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
            duration_ms: None,
            input_excerpt: None,
            output_excerpt: None,
            started_at: now.clone(),
            ended_at: Some(now),
        }
    }

    fn emit(&self, mut span: SpanRecord) {
        if let Some(trial) = &self.attribution.trial {
            trial.stamp(&mut span);
        }
        self.store.record(span);
    }

    fn note_child_failure(&self, span_id: &str, class: Option<FailureClass>) {
        if let Ok(mut slot) = self.failed_child.lock() {
            *slot = Some((span_id.to_owned(), class));
        }
    }

    /// Merged into the span's attributes when it closes.
    pub fn set_attribute(&self, key: &str, value: serde_json::Value) {
        if let Ok(mut attributes) = self.attributes.lock() {
            attributes.insert(key.to_owned(), value);
        }
    }

    pub fn record_llm_call(
        &self,
        call: &LlmCall,
        response_excerpt: &str,
        usage: &Usage,
        timing: LlmTiming,
        status: SpanStatus,
        reported: Option<&Usage>,
    ) {
        let failed = status == SpanStatus::Error;
        let mut span = self.leaf(SpanKind::LlmCall, "llm_call", status);
        if failed {
            let class = classify(response_excerpt, Some(FailureClass::ProviderError));
            span.failure_class = class.map(|class| class.as_str().to_owned());
            self.note_child_failure(&span.span_id, class);
        }
        let mut attributes = self.prefix_attributes(&span, call);
        if let Some(object) = attributes.as_object_mut() {
            object.extend(call.analytics(reported));
            if let Some(ttft_ms) = timing.ttft_ms.filter(|ms| *ms >= 0) {
                object.insert("ttftMs".into(), ttft_ms.into());
            }
        }
        span.attributes_json = Some(attributes.to_string());
        span.provider = Some(self.provider.clone());
        span.model = Some(self.model.clone());
        span.auth_method = Some(self.auth_method.clone());
        span.prompt_tokens = Some(i64::from(usage.prompt_tokens));
        span.completion_tokens = Some(i64::from(usage.completion_tokens));
        span.cache_read_tokens = usage.cache_read_tokens.map(i64::from);
        span.cache_write_tokens = usage.cache_write_tokens.map(i64::from);
        span.cost_micro_usd = Some(estimate_cost_micro_usd(&self.provider, &self.model, usage));
        span.duration_ms = Some(timing.duration_ms);
        span.input_excerpt = Some(call.excerpt.clone());
        span.output_excerpt = Some(response_excerpt.to_owned());
        if let Some(trial) = &self.attribution.trial {
            trial.stamp(&mut span);
        }
        if let Some(context) = &call.context {
            self.store.record_context(span, context.clone());
        } else {
            self.store.record(span);
        }
    }

    /// Records a failed LLM call; a provider failure also tags this span.
    pub fn record_llm_failure(
        &self,
        call: &LlmCall,
        error: &rushdino_common::AppError,
        duration_ms: i64,
    ) {
        let message = format!("llm error: {error}");
        let mut span = self.leaf(SpanKind::LlmCall, "llm_call", SpanStatus::Error);
        let mut attributes = self.prefix_attributes(&span, call);
        if let Some(object) = attributes.as_object_mut() {
            object.extend(call.analytics(None));
        }
        let class = match error {
            rushdino_common::AppError::ProviderFailed(failure) => {
                attributes["errorKind"] = failure.kind.as_str().into();
                attributes["httpStatus"] = failure.http_status.into();
                self.set_attribute("errorKind", attributes["errorKind"].clone());
                if let Some(status) = failure.http_status {
                    self.set_attribute("httpStatus", status.into());
                }
                Some(match failure.kind {
                    rushdino_common::ProviderErrorKind::Timeout => FailureClass::Timeout,
                    _ => FailureClass::ProviderError,
                })
            }
            _ => classify(&message, Some(FailureClass::ProviderError)),
        };
        span.attributes_json = Some(attributes.to_string());
        span.failure_class = class.map(|class| class.as_str().to_owned());
        self.note_child_failure(&span.span_id, class);
        span.provider = Some(self.provider.clone());
        span.model = Some(self.model.clone());
        span.auth_method = Some(self.auth_method.clone());
        span.duration_ms = Some(duration_ms);
        span.input_excerpt = Some(call.excerpt.clone());
        span.output_excerpt = Some(message);
        self.emit(span);
    }

    /// `prefixDigest`, plus `cache_prefix_changed` when the conversation's
    /// prefix differs from its previous call in the same Epoch.
    fn prefix_attributes(&self, span: &SpanRecord, call: &LlmCall) -> serde_json::Value {
        let mut attributes = serde_json::json!({ "prefixDigest": call.prefix_digest });
        let (Some(conversation), Some(epoch)) = (&span.conversation_id, &span.epoch_id) else {
            return attributes;
        };
        if !call.compare_prefix {
            return attributes;
        }
        if let Some(previous) = self
            .store
            .swap_prefix(conversation, epoch, &call.prefix_digest)
        {
            tracing::warn!(
                conversation_id = %conversation,
                epoch_id = %epoch,
                "prompt prefix changed within an epoch"
            );
            attributes["cache_prefix_changed"] = true.into();
            attributes["previousPrefixDigest"] = previous.into();
        }
        attributes
    }

    /// A `control` Span under this one: a pause, cap hit or kill-switch change.
    pub fn record_control(&self, name: &str, reason: &str, attributes: serde_json::Value) {
        let mut span = self.leaf(SpanKind::Control, name, SpanStatus::Ok);
        let mut attributes = attributes;
        attributes["reason"] = reason.into();
        span.attributes_json = Some(attributes.to_string());
        span.duration_ms = Some(0);
        span.output_excerpt = Some(reason.to_owned());
        self.emit(span);
    }

    pub fn record_tool_call(
        &self,
        tool_name: &str,
        args_excerpt: &str,
        result: &str,
        duration_ms: i64,
        failure_kind: Option<&str>,
    ) -> String {
        let mut attributes = serde_json::Map::new();
        attributes.insert("resultBytes".into(), result.len().into());
        attributes.insert(
            "resultTokens".into(),
            rushdino_providers::estimate_tokens(result).into(),
        );
        let status = if failure_kind.is_some() {
            SpanStatus::Error
        } else {
            SpanStatus::Ok
        };
        let mut span = self.leaf(SpanKind::ToolCall, tool_name, status);
        if let Some(kind) = failure_kind {
            let class = if kind == "loop_stall" {
                FailureClass::LoopStall
            } else {
                FailureClass::ToolError
            };
            span.failure_class = Some(class.as_str().to_owned());
            attributes.insert("errorKind".into(), kind.into());
        }
        span.attributes_json = Some(serde_json::Value::Object(attributes).to_string());
        span.provider = Some(self.provider.clone()).filter(|p| !p.is_empty());
        span.model = Some(self.model.clone()).filter(|m| !m.is_empty());
        span.duration_ms = Some(duration_ms);
        span.input_excerpt = Some(args_excerpt.to_owned());
        span.output_excerpt = Some(result.chars().take(2000).collect());
        let span_id = span.span_id.clone();
        self.emit(span);
        span_id
    }

    pub fn finish_ok(&self, output_excerpt: Option<&str>) {
        self.finish(SpanStatus::Ok, None, None, output_excerpt);
    }

    /// Classifies from the child failure that caused this one, else from `output_excerpt`.
    pub fn finish_error(&self, output_excerpt: Option<&str>) {
        let child = self.failed_child.lock().ok().and_then(|slot| slot.clone());
        let (class, cause) = match child {
            Some((span_id, class)) => (
                class.or_else(|| classify(output_excerpt.unwrap_or_default(), None)),
                Some(span_id),
            ),
            None => {
                let fallback = match self.kind {
                    SpanKind::AgentRun => Some(FailureClass::ToolError),
                    _ => None,
                };
                (classify(output_excerpt.unwrap_or_default(), fallback), None)
            }
        };
        self.finish(SpanStatus::Error, class, cause, output_excerpt);
    }

    pub fn finish(
        &self,
        status: SpanStatus,
        failure_class: Option<FailureClass>,
        caused_by: Option<String>,
        output_excerpt: Option<&str>,
    ) {
        if status == SpanStatus::Error {
            if let Some(parent) = &self.parent {
                parent.note_child_failure(&self.span_id, failure_class);
            }
        }
        let attributes = self
            .attributes
            .lock()
            .ok()
            .filter(|attributes| !attributes.is_empty())
            .map(|attributes| serde_json::Value::Object(attributes.clone()));
        self.store.finish(SpanFinish {
            span_id: self.span_id.clone(),
            epoch_id: self.epoch(),
            status,
            failure_class,
            caused_by,
            attributes,
            output_excerpt: output_excerpt.map(str::to_owned),
            duration_ms: self.started.elapsed().as_millis() as i64,
        });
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
