use chrono::TimeZone as _;
use serde_json::json;

use super::model::{
    LoadState, MetricsRange, TraceMetrics, UNAVAILABLE, compact, duration, label, metrics_path,
    number, percent,
};
use super::should_reload_on_usage_observe;

#[test]
fn decodes_live_trace_metrics_payload_and_computes_totals() {
    let raw = json!({
        "traces": 42,
        "failedTraces": 2,
        "llmCalls": 85,
        "toolCalls": 30,
        "toolErrors": 1,
        "promptTokens": 125000,
        "completionTokens": 18500,
        "cacheReadTokens": 90000,
        "cacheWriteTokens": 12000,
        "cacheHitRate": 0.72,
        "avgDurationMs": 2450.0,
        "avgTtftMs": 420.0,
        "byBot": [{
            "botId": "main",
            "traces": 30,
            "failedTraces": 1,
            "llmCalls": 60,
            "toolCalls": 20,
            "toolErrors": 0,
            "promptTokens": 95000,
            "completionTokens": 14000,
            "cacheReadTokens": 70000,
            "cacheWriteTokens": 10000,
            "cacheHitRate": 0.7368
        }],
        "byModel": [{
            "provider": "anthropic",
            "model": "claude-sonnet-4-5",
            "llmCalls": 60,
            "promptTokens": 95000,
            "completionTokens": 14000,
            "cacheReadTokens": 70000,
            "cacheWriteTokens": 10000,
            "cacheHitRate": 0.7368,
            "avgDurationMs": 2100.0,
            "avgTtftMs": 380.0
        }],
        "byKind": [{
            "kind": "turn",
            "traces": 38,
            "failedTraces": 2,
            "avgDurationMs": 2600.0
        }]
    });

    let metrics: TraceMetrics = serde_json::from_value(raw).expect("TraceMetrics parses");
    assert!(!metrics.is_empty());
    assert_eq!(metrics.total_tokens(), 143_500);
    assert_eq!(metrics.by_bot.len(), 1);
    assert_eq!(metrics.by_bot[0].total_tokens(), 109_000);
    assert_eq!(metrics.by_model[0].provider, "anthropic");
    assert_eq!(metrics.by_kind[0].kind, "turn");
}

#[test]
fn metrics_path_encodes_from_query_or_omits_for_all() {
    let now = chrono::Utc
        .with_ymd_and_hms(2026, 12, 24, 12, 0, 0)
        .unwrap();
    assert_eq!(metrics_path(MetricsRange::All, now), "/api/metrics");
    let day = metrics_path(MetricsRange::Day, now);
    assert!(day.starts_with("/api/metrics?from=2026-12-23T12%3A00%3A00"));
    let week = metrics_path(MetricsRange::Week, now);
    assert!(week.starts_with("/api/metrics?from=2026-12-17T12%3A00%3A00"));
}

#[test]
fn formatting_helpers_handle_missing_and_boundary_values() {
    assert_eq!(number(None), UNAVAILABLE);
    assert_eq!(number(Some(1234.5)), "1,234.5");
    assert_eq!(compact(950), "950");
    assert_eq!(compact(12_340), "12.3K");
    assert_eq!(compact(999_950), "1M");
    assert_eq!(percent(Some(0.725)), "72.5%");
    assert_eq!(percent(None), UNAVAILABLE);
    assert_eq!(duration(Some(420.0)), "420 ms");
    assert_eq!(duration(Some(2450.0)), "2.5 s");
    assert_eq!(duration(None), UNAVAILABLE);
    assert_eq!(label("tool_call"), "Tool Call");
}

#[test]
fn load_state_ignores_stale_generation_and_keeps_data_on_error() {
    let mut state = LoadState::default();
    let g1 = state.start();
    let g2 = state.start();
    let first = TraceMetrics {
        traces: 5,
        ..Default::default()
    };
    state.finish(g1, Ok(first.clone()));
    assert!(state.data.is_none());
    assert!(state.loading);

    state.finish(g2, Ok(first.clone()));
    assert_eq!(state.data.as_ref(), Some(&first));
    assert!(!state.loading);

    let g3 = state.start();
    state.finish(g3, Err("timeout".to_owned()));
    assert_eq!(state.data.as_ref(), Some(&first));
    assert_eq!(state.error.as_deref(), Some("timeout"));
}

#[test]
fn observe_reload_suppresses_duplicates_when_visible_and_loaded() {
    assert!(should_reload_on_usage_observe(true, false, false, false));
    assert!(should_reload_on_usage_observe(true, true, true, false));
    assert!(!should_reload_on_usage_observe(true, true, false, false));
    assert!(!should_reload_on_usage_observe(true, false, true, true));
    assert!(!should_reload_on_usage_observe(false, false, true, false));
}
