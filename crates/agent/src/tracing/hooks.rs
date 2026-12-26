use std::time::Instant;

use rushdino_common::digest::sha256_hex;
use rushdino_common::models::Role;
use rushdino_providers::types::{ChatRequest, ChatResponse, Usage};
use serde_json::{Map, Value};

use super::{
    breakdown::PromptEstimate,
    context::{LlmTiming, TraceContext},
    purpose::Purpose,
    types::SpanStatus,
};

/// One provider request as it is sent: excerpt, cacheable-prefix digest,
/// purpose, prompt-token estimate and start time.
#[derive(Debug, Clone)]
pub struct LlmCall {
    pub(crate) identity: Option<super::ModelIdentity>,
    pub(crate) context: Option<super::request_context::RequestContext>,
    pub(crate) excerpt: String,
    pub(crate) prefix_digest: String,
    /// False for side calls whose prompt does not share the conversation prefix.
    pub(crate) compare_prefix: bool,
    pub(crate) started: Instant,
    purpose: Purpose,
    estimate: PromptEstimate,
    tool_images: usize,
    tool_audio: usize,
    user_attachments: usize,
}

impl LlmCall {
    pub fn start(request: &ChatRequest, purpose: Purpose) -> Self {
        Self {
            identity: None,
            context: None,
            excerpt: super::excerpt_of_messages(&request.messages, 2000),
            prefix_digest: prefix_digest(request),
            compare_prefix: purpose.shares_prefix(),
            started: Instant::now(),
            purpose,
            estimate: PromptEstimate::of(request),
            tool_images: request
                .messages
                .iter()
                .filter(|m| m.tool_image.is_some())
                .count(),
            tool_audio: request
                .messages
                .iter()
                .filter(|m| m.role == Role::Tool)
                .map(|m| m.attachments.len())
                .sum(),
            user_attachments: request
                .messages
                .iter()
                .filter(|m| m.role == Role::User)
                .map(|m| m.attachments.len())
                .sum(),
        }
    }

    pub fn with_context(
        mut self,
        request: &ChatRequest,
        trace: Option<&std::sync::Arc<TraceContext>>,
    ) -> Self {
        self.context = trace.map(|trace| {
            super::request_context::RequestContext::capture(request, |text, limit| {
                trace.store.redact_with_limit(text, limit)
            })
        });
        self
    }

    fn elapsed_ms(&self) -> i64 {
        self.started.elapsed().as_millis() as i64
    }

    /// `purpose` and `promptBreakdown`, scaled only to provider-reported usage.
    pub(crate) fn analytics(&self, reported: Option<&Usage>) -> Map<String, Value> {
        let (breakdown, scaled) = self
            .estimate
            .render(reported.map(|usage| u64::from(usage.prompt_tokens)));
        let mut attributes = Map::new();
        attributes.insert("purpose".into(), self.purpose.as_str().into());
        if self.tool_images != 0 {
            attributes.insert("toolImageCount".into(), self.tool_images.into());
        }
        if self.tool_audio != 0 {
            attributes.insert("toolAudioCount".into(), self.tool_audio.into());
        }
        if self.user_attachments != 0 {
            attributes.insert("userAttachmentCount".into(), self.user_attachments.into());
        }
        attributes.insert("promptBreakdown".into(), breakdown);
        attributes.insert("breakdownScaled".into(), scaled.into());
        let offered = self.estimate.offered_skills();
        if !offered.is_empty() {
            attributes.insert("offeredSkills".into(), Value::Array(offered));
        }
        attributes
    }
}

/// Digest of what a provider caches ahead of the history: system layers, then tools in sent order.
pub fn prefix_digest(request: &ChatRequest) -> String {
    let system = request.system_layers.clone().unwrap_or_else(|| {
        request
            .messages
            .iter()
            .filter(|m| m.role == Role::System)
            .map(|m| m.content.clone())
            .collect()
    });
    let tools: Vec<_> = request
        .tools
        .iter()
        .flatten()
        .map(|t| (&t.name, &t.description, &t.parameters))
        .collect();
    let bytes = serde_json::to_vec(&(system, tools)).expect("prompt prefix serializes");
    sha256_hex(bytes)
}

pub fn note_llm_call(
    trace: Option<&std::sync::Arc<TraceContext>>,
    call: &LlmCall,
    result: &rushdino_common::Result<ChatResponse>,
) {
    match result {
        Ok(resp) => note_llm_ok(trace, call, resp, resp.usage.as_ref()),
        Err(err) => note_llm_failure(trace, call, err),
    }
}

pub fn note_llm_failure(
    trace: Option<&std::sync::Arc<TraceContext>>,
    call: &LlmCall,
    error: &rushdino_common::AppError,
) {
    if let Some(trace) = trace {
        trace.record_llm_failure(call, error, call.elapsed_ms());
    }
}

/// `response.usage` may be an estimate; `reported` is what the provider sent.
pub fn note_llm_ok(
    trace: Option<&std::sync::Arc<TraceContext>>,
    call: &LlmCall,
    response: &ChatResponse,
    reported: Option<&Usage>,
) {
    let Some(trace) = trace else { return };
    let usage = response.usage.clone().unwrap_or_default();
    let excerpt: String = response.content.chars().take(2000).collect();
    trace.record_llm_call(
        call,
        &excerpt,
        &usage,
        LlmTiming {
            duration_ms: call.elapsed_ms(),
            ttft_ms: response.ttft_ms,
        },
        SpanStatus::Ok,
        reported,
    );
}

pub fn note_tool_call(
    trace: Option<&std::sync::Arc<TraceContext>>,
    tool_name: &str,
    args: &serde_json::Value,
    result: &str,
    duration_ms: i64,
    failure_kind: Option<&str>,
) -> Option<String> {
    let trace = trace?;
    let args_excerpt: String = serde_json::to_string(args)
        .unwrap_or_default()
        .chars()
        .take(2000)
        .collect();
    Some(trace.record_tool_call(tool_name, &args_excerpt, result, duration_ms, failure_kind))
}

#[cfg(test)]
#[path = "hooks_ttft_tests.rs"]
mod ttft_tests;
