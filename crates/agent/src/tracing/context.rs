use std::sync::{Arc, Mutex, OnceLock};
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
    pub agent_id: Option<String>,
    pub epoch_id: Option<String>,
}

impl Attribution {
    fn overlay(&self, other: Attribution) -> Attribution {
        Attribution {
            conversation_id: other.conversation_id.or(self.conversation_id.clone()),
            agent_id: other.agent_id.or(self.agent_id.clone()),
            epoch_id: other.epoch_id.or(self.epoch_id.clone()),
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
    bot_account: OnceLock<(String, String)>,
    parent: Option<Arc<TraceContext>>,
    started: Instant,
    failed_child: Mutex<Option<(String, Option<FailureClass>)>>,
    attributes: Mutex<serde_json::Map<String, serde_json::Value>>,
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

    fn current_attribution(&self) -> Attribution {
        self.attribution.clone()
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
        let inherited_bot = parent.as_ref().and_then(|parent| {
            let (bot_id, account_id) = parent.bot_account()?;
            if start
                .attribution
                .agent_id
                .as_deref()
                .is_none_or(|id| id == bot_id)
            {
                Some((bot_id.to_owned(), account_id.to_owned()))
            } else {
                None
            }
        });
        let attribution = inherited.overlay(start.attribution);
        let kind = start.kind;
        let record = SpanRecord {
            span_id: span_id.clone(),
            trace_id: trace_id.clone(),
            parent_span_id: parent.as_ref().map(|p| p.span_id.clone()),
            kind: kind.clone(),
            name: start.name.to_owned(),
            status: SpanStatus::Running,
            conversation_id: attribution.conversation_id.clone(),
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
        store.record(record);
        let bot_account = OnceLock::new();
        if let Some(account) = inherited_bot {
            let _ = bot_account.set(account);
        }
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
            attribution,
            bot_account,
        })
    }

    /// Bind the bot lifetime captured when this run was admitted.
    pub fn bind_bot_account(&self, bot_id: &str, account_id: &str) {
        let _ = self
            .bot_account
            .set((bot_id.to_owned(), account_id.to_owned()));
    }

    pub fn bot_account(&self) -> Option<(&str, &str)> {
        self.bot_account
            .get()
            .map(|(bot, account)| (bot.as_str(), account.as_str()))
    }

    /// Record service use against the captured bot lifetime, without failing the run.
    pub async fn record_bot_service(&self, service_key: &str) {
        let Some((_, account_id)) = self.bot_account() else {
            return;
        };
        let result = async {
            let identity = rushdino_common::bot_service_identity::resolve_for_account(
                self.store.pool(),
                account_id,
                service_key,
            )
            .await?;
            rushdino_common::bot_service_identity::record_trace(
                self.store.pool(),
                &self.trace_id,
                &identity,
            )
            .await
        }
        .await;
        if let Err(error) = result {
            tracing::warn!(%error, "trace bot service attribution failed");
        }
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

    fn emit(&self, span: SpanRecord) {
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
        let identity = call.identity.clone().unwrap_or_else(|| self.identity());
        let dream_call = crate::tracing::dream_telemetry::attributes().is_some();
        span.cost_micro_usd = if dream_call
            && (reported.is_none()
                || !rushdino_common::pricing::has_price(&identity.provider, &identity.model))
        {
            None
        } else {
            Some(estimate_cost_micro_usd(
                &identity.provider,
                &identity.model,
                usage,
            ))
        };
        span.provider = Some(identity.provider);
        span.model = Some(identity.model);
        span.auth_method = Some(identity.auth_method);
        span.prompt_tokens =
            (!dream_call || reported.is_some()).then_some(i64::from(usage.prompt_tokens));
        span.completion_tokens =
            (!dream_call || reported.is_some()).then_some(i64::from(usage.completion_tokens));
        span.cache_read_tokens = usage.cache_read_tokens.map(i64::from);
        span.cache_write_tokens = usage.cache_write_tokens.map(i64::from);
        span.duration_ms = Some(timing.duration_ms);
        span.input_excerpt = Some(call.excerpt.clone());
        span.output_excerpt = Some(response_excerpt.to_owned());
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
                    rushdino_common::ProviderErrorKind::Timeout
                    | rushdino_common::ProviderErrorKind::FirstSignalTimeout
                    | rushdino_common::ProviderErrorKind::StreamStalled => FailureClass::Timeout,
                    _ => FailureClass::ProviderError,
                })
            }
            _ => classify(&message, Some(FailureClass::ProviderError)),
        };
        span.attributes_json = Some(attributes.to_string());
        span.failure_class = class.map(|class| class.as_str().to_owned());
        self.note_child_failure(&span.span_id, class);
        let identity = call.identity.clone().unwrap_or_else(|| self.identity());
        span.provider = Some(identity.provider);
        span.model = Some(identity.model);
        span.auth_method = Some(identity.auth_method);
        span.duration_ms = Some(duration_ms);
        span.input_excerpt = Some(call.excerpt.clone());
        span.output_excerpt = Some(message);
        self.emit(span);
    }

    fn prefix_attributes(&self, span: &SpanRecord, call: &LlmCall) -> serde_json::Value {
        let mut object = serde_json::Map::new();
        object.insert("prefixDigest".into(), call.prefix_digest.clone().into());
        if let Some((stage, issue)) = crate::tracing::dream_telemetry::attributes() {
            object.insert("dreamStage".into(), stage.into());
            if let Some(id) = crate::tracing::dream_telemetry::proposal_id() {
                object.insert("dreamProposal".into(), id.into());
            }
            if let Some(issue) = issue {
                object.insert("dreamIssue".into(), issue.into());
            }
        }
        if call.compare_prefix {
            if let Some(conv_id) = span.conversation_id.as_deref() {
                if let Some(previous) = self.store.swap_prefix(conv_id, &call.prefix_digest) {
                    tracing::warn!(
                        conversation_id = conv_id,
                        previous_prefix_digest = %previous,
                        prefix_digest = %call.prefix_digest,
                        "prompt cache prefix changed between calls"
                    );
                    object.insert("cache_prefix_changed".into(), true.into());
                    object.insert("previousPrefixDigest".into(), previous.into());
                }
            }
        }
        serde_json::Value::Object(object)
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
        if tool_name == "tool_search" && failure_kind.is_none() {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(result) {
                let outcome = if value["available"].is_array() {
                    "listed"
                } else if value["candidates"].is_array() {
                    "candidates"
                } else if value["loaded"]
                    .as_array()
                    .is_some_and(|items| !items.is_empty())
                {
                    "loaded"
                } else {
                    "miss"
                };
                attributes.insert("discoveryOutcome".into(), outcome.into());
            }
        }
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
            epoch_id: self.attribution.epoch_id.clone(),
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
    let reads = crate::tool_orchestrator::space_reads(messages);
    for message in messages.iter().rev().take(4) {
        if reads.contains(message.id.as_str()) {
            continue;
        }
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

#[cfg(test)]
#[path = "service_identity_tests.rs"]
mod service_identity_tests;
