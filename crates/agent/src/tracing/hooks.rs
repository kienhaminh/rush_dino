use std::time::Instant;

use rushdino_providers::types::ChatResponse;

use super::{context::TraceContext, types::SpanStatus};

pub fn note_llm_call<E: std::fmt::Display>(
    trace: Option<&std::sync::Arc<TraceContext>>,
    request_excerpt: &str,
    result: &std::result::Result<ChatResponse, E>,
    started: Instant,
) {
    match result {
        Ok(resp) => note_llm_ok(trace, request_excerpt, resp, started),
        Err(err) => note_llm_err(trace, request_excerpt, &err.to_string(), started),
    }
}

pub fn note_llm_ok(
    trace: Option<&std::sync::Arc<TraceContext>>,
    request_excerpt: &str,
    response: &ChatResponse,
    started: Instant,
) {
    let Some(trace) = trace else { return };
    let usage = response.usage.clone().unwrap_or_default();
    let excerpt: String = response.content.chars().take(2000).collect();
    trace.record_llm_call(
        request_excerpt,
        &excerpt,
        &usage,
        started.elapsed().as_millis() as i64,
        SpanStatus::Ok,
    );
}

pub fn note_llm_err(
    trace: Option<&std::sync::Arc<TraceContext>>,
    request_excerpt: &str,
    err: &str,
    started: Instant,
) {
    let Some(trace) = trace else { return };
    let excerpt = format!("llm error: {err}");
    trace.record_llm_call(
        request_excerpt,
        &excerpt,
        &Default::default(),
        started.elapsed().as_millis() as i64,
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
    ))
}

pub fn note_max_iterations(trace: Option<&std::sync::Arc<TraceContext>>) {
    if let Some(trace) = trace {
        trace.set_finish_attribute("maxIterationsReached", serde_json::Value::Bool(true));
    }
}
