use std::time::Instant;

use rushdino_common::models::Role;
use rushdino_providers::types::{ChatRequest, ChatResponse};
use sha2::{Digest, Sha256};

use super::{context::TraceContext, types::SpanStatus};

/// One provider request as it is sent: excerpt, cacheable-prefix digest and start time.
#[derive(Debug, Clone)]
pub struct LlmCall {
    pub(crate) excerpt: String,
    pub(crate) prefix_digest: String,
    /// False for requests that change the prefix by design, e.g. the no-tools wrap-up.
    pub(crate) compare_prefix: bool,
    pub(crate) started: Instant,
}

impl LlmCall {
    pub fn start(request: &ChatRequest) -> Self {
        Self {
            excerpt: super::excerpt_of_messages(&request.messages, 2000),
            prefix_digest: prefix_digest(request),
            compare_prefix: true,
            started: Instant::now(),
        }
    }

    pub fn wrap_up(request: &ChatRequest) -> Self {
        Self {
            compare_prefix: false,
            ..Self::start(request)
        }
    }

    fn elapsed_ms(&self) -> i64 {
        self.started.elapsed().as_millis() as i64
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
    format!("{:x}", Sha256::digest(bytes))
}

pub fn note_llm_call(
    trace: Option<&std::sync::Arc<TraceContext>>,
    call: &LlmCall,
    result: &rushdino_common::Result<ChatResponse>,
) {
    match result {
        Ok(resp) => note_llm_ok(trace, call, resp),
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

pub fn note_llm_ok(
    trace: Option<&std::sync::Arc<TraceContext>>,
    call: &LlmCall,
    response: &ChatResponse,
) {
    let Some(trace) = trace else { return };
    let usage = response.usage.clone().unwrap_or_default();
    let excerpt: String = response.content.chars().take(2000).collect();
    trace.record_llm_call(call, &excerpt, &usage, call.elapsed_ms(), SpanStatus::Ok);
}

pub fn note_llm_err(trace: Option<&std::sync::Arc<TraceContext>>, call: &LlmCall, err: &str) {
    let Some(trace) = trace else { return };
    let excerpt = format!("llm error: {err}");
    trace.record_llm_call(
        call,
        &excerpt,
        &Default::default(),
        call.elapsed_ms(),
        SpanStatus::Error,
    );
}

pub fn note_tool_call(
    trace: Option<&std::sync::Arc<TraceContext>>,
    tool_name: &str,
    args: &serde_json::Value,
    result: &str,
    duration_ms: i64,
    is_error: bool,
    loop_stall: bool,
) -> Option<String> {
    let trace = trace?;
    let args_excerpt: String = serde_json::to_string(args)
        .unwrap_or_default()
        .chars()
        .take(2000)
        .collect();
    let result_excerpt: String = result.chars().take(2000).collect();
    Some(trace.record_tool_call(
        tool_name,
        &args_excerpt,
        &result_excerpt,
        duration_ms,
        is_error,
        loop_stall,
    ))
}
