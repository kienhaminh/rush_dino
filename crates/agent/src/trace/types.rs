//! Public trace span, listing, and aggregated usage/cache-metric types.
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One recorded execution span (root `turn`/`compaction`/`dream`/`greeting` or child `llm_call`/`tool_call`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceSpan {
    pub span_id: String,
    pub trace_id: String,
    pub parent_span_id: Option<String>,
    pub bot_id: String,
    pub conversation_id: Option<String>,
    pub kind: String,
    pub name: String,
    pub status: String,
    pub failure_class: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub prompt_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub ttft_ms: Option<i64>,
    pub duration_ms: Option<i64>,
    pub input_excerpt: Option<String>,
    pub output_excerpt: Option<String>,
    pub attributes: Option<Value>,
    pub started_at: String,
    pub ended_at: Option<String>,
}

/// Summary row for a completed or active trace returned by `GET /api/traces`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceSummary {
    pub trace_id: String,
    pub bot_id: String,
    pub conversation_id: Option<String>,
    pub kind: String,
    pub name: String,
    pub status: String,
    pub failure_class: Option<String>,
    pub duration_ms: Option<i64>,
    pub started_at: String,
    pub span_count: u64,
    pub prompt_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
}

/// Paginated list of root traces.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceList {
    pub items: Vec<TraceSummary>,
    pub total: u64,
}

/// Full span tree for one trace returned by `GET /api/traces/:id`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceDetail {
    pub trace_id: String,
    pub spans: Vec<TraceSpan>,
}

/// Filter and pagination options for [`super::TraceStore::list_traces`].
#[derive(Debug, Clone, Default)]
pub struct TraceQuery {
    pub bot_id: Option<String>,
    pub conversation_id: Option<String>,
    pub kind: Option<String>,
    pub status: Option<String>,
    pub from: Option<String>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

/// Filter options for [`super::TraceStore::metrics`].
#[derive(Debug, Clone, Default)]
pub struct MetricsQuery {
    pub bot_id: Option<String>,
    pub conversation_id: Option<String>,
    pub from: Option<String>,
}

/// Aggregated token usage, prompt-cache hit rate, latency, and error breakdown.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceMetrics {
    pub traces: u64,
    pub failed_traces: u64,
    pub llm_calls: u64,
    pub tool_calls: u64,
    pub tool_errors: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub cache_hit_rate: Option<f64>,
    pub avg_duration_ms: Option<f64>,
    pub avg_ttft_ms: Option<f64>,
    pub by_bot: Vec<BotMetrics>,
    pub by_model: Vec<ModelMetrics>,
    pub by_kind: Vec<KindMetrics>,
}

/// Per-bot usage and cache-hit breakdown.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotMetrics {
    pub bot_id: String,
    pub traces: u64,
    pub failed_traces: u64,
    pub llm_calls: u64,
    pub tool_calls: u64,
    pub tool_errors: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub cache_hit_rate: Option<f64>,
}

/// Per-provider/model usage and latency breakdown.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelMetrics {
    pub provider: String,
    pub model: String,
    pub llm_calls: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub cache_hit_rate: Option<f64>,
    pub avg_duration_ms: Option<f64>,
    pub avg_ttft_ms: Option<f64>,
}

/// Per-trace-kind (`turn`, `compaction`, `dream`, `greeting`) summary.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KindMetrics {
    pub kind: String,
    pub traces: u64,
    pub failed_traces: u64,
    pub avg_duration_ms: Option<f64>,
}

pub(crate) struct NewSpan<'a> {
    pub span_id: &'a str,
    pub trace_id: &'a str,
    pub parent_span_id: Option<&'a str>,
    pub bot_id: &'a str,
    pub conversation_id: Option<&'a str>,
    pub kind: &'a str,
    pub name: &'a str,
    pub provider: Option<&'a str>,
    pub model: Option<&'a str>,
    pub input_excerpt: Option<String>,
    pub attributes: Option<Value>,
}

pub(crate) struct SpanFinish {
    pub status: &'static str,
    pub failure_class: Option<String>,
    pub prompt_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub ttft_ms: Option<i64>,
    pub duration_ms: Option<i64>,
    pub output_excerpt: Option<String>,
}

pub(crate) fn cache_hit_rate(
    prompt_tokens: u64,
    cache_read_tokens: u64,
    has_cache: bool,
) -> Option<f64> {
    if !has_cache || prompt_tokens == 0 {
        return None;
    }
    Some((cache_read_tokens as f64 / prompt_tokens as f64).clamp(0.0, 1.0))
}
