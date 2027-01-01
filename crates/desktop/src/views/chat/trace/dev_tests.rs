use std::collections::HashSet;

use chrono::{TimeZone, Utc};
use serde_json::json;

use super::model::{
    SpanFilter, StatusFilter, TimeFilter, TraceDetail, TraceScope, detail_blocks,
    detail_refresh_ms, detail_sections, pager_label, row_tokens, trace_cost, trace_duration,
    traces_path,
};

fn trace() -> TraceDetail {
    serde_json::from_value(json!({ "traceId": "t1", "spans": [
        { "spanId": "root", "kind": "turn", "name": "turn", "status": "error", "conversationId": "c1",
          "provider": "codex", "model": "gpt", "startedAt": "2026-12-01T10:00:00Z", "endedAt": "2026-12-01T10:00:10Z",
          "durationMs": 10000, "attributes": { "causedBySpanId": "tool" } },
        { "spanId": "llm1", "parentSpanId": "root", "kind": "llm_call", "name": "chat", "status": "ok", "conversationId": "c1",
          "provider": "codex", "model": "gpt", "promptTokens": 1000, "completionTokens": 50, "cacheReadTokens": 600,
          "costMicroUsd": 1500, "durationMs": 2000, "startedAt": "2026-12-01T10:00:00Z", "endedAt": "2026-12-01T10:00:02Z",
          "attributes": { "purpose": "chat", "breakdownScaled": true, "promptBreakdown": {
            "l1Static": 100, "l2Slow": 100, "l3Fast": 100, "toolDefinitions": { "total": 200 }, "history": 300,
            "ephemeralContext": 50, "toolResults": 100, "unattributed": 50 } } },
        { "spanId": "ok-tool", "parentSpanId": "root", "kind": "tool_call", "name": "grep", "status": "error",
          "durationMs": 100, "startedAt": "2026-12-01T10:00:03Z", "endedAt": "2026-12-01T10:00:03.100Z" },
        { "spanId": "tool", "parentSpanId": "root", "kind": "tool_call", "name": "bash", "status": "error",
          "failureClass": "exit_1", "durationMs": 5000, "startedAt": "2026-12-01T10:00:04Z", "endedAt": "2026-12-01T10:00:09Z" },
        { "spanId": "child", "parentSpanId": "tool", "kind": "process", "name": "sh", "status": "running",
          "startedAt": "2026-12-01T10:00:05Z" }
    ] }))
    .unwrap()
}

#[test]
fn traces_path_encodes_filters_and_pager_label_formats_ranges() {
    let opened = Utc.with_ymd_and_hms(2026, 12, 1, 12, 0, 0).unwrap();
    assert_eq!(
        traces_path(
            TraceScope::Conversation,
            StatusFilter::Any,
            TimeFilter::Any,
            0,
            opened
        ),
        "/api/traces?limit=50&offset=0&conversationId=desktop"
    );
    assert_eq!(
        traces_path(
            TraceScope::All,
            StatusFilter::Errors,
            TimeFilter::Day,
            50,
            opened
        ),
        "/api/traces?limit=50&offset=50&status=error&from=2026-11-30T12%3A00%3A00.000Z"
    );
    assert_eq!(pager_label(0, 40.0), None);
    assert_eq!(pager_label(50, 120.0).as_deref(), Some("51–100"));
}

#[test]
fn trace_detail_resolves_root_cause_failure_path_and_refresh_interval() {
    let t = trace();
    assert_eq!(
        t.failure_path(),
        ["root", "tool"],
        "causedBySpanId wins over the first failed child"
    );
    assert_eq!(t.default_selection().as_deref(), Some("tool"));
    assert_eq!(
        t.failure_link().as_deref(),
        Some("Failed at tool_call “bash”: exit_1")
    );
    assert_eq!(detail_refresh_ms(Some(&t)), 2_000, "a span still runs");

    let mut root_only = t.clone();
    root_only
        .spans
        .iter_mut()
        .skip(1)
        .for_each(|s| s.status = "ok".into());
    root_only.spans[0].attributes = None;
    assert_eq!(root_only.failure_path(), ["root"]);
    assert_eq!(
        root_only.failure_span().map(|s| s.span_id.as_str()),
        Some("root"),
        "only the root failed"
    );
}

#[test]
fn trace_detail_rows_handles_tree_folding_filters_and_timeline_bars() {
    let t = trace();
    let ids = |rows: Vec<super::model::SpanRow>| {
        rows.into_iter()
            .map(|r| (r.span_id, r.depth))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        ids(t.rows(SpanFilter::All, &HashSet::new())),
        [
            ("root".into(), 0),
            ("llm1".into(), 1),
            ("ok-tool".into(), 1),
            ("tool".into(), 1),
            ("child".into(), 2)
        ]
    );
    let collapsed: HashSet<String> = ["tool".to_owned()].into();
    assert_eq!(
        t.rows(SpanFilter::All, &collapsed).len(),
        4,
        "a collapsed span hides its subtree"
    );
    assert_eq!(
        ids(t.rows(SpanFilter::Llm, &HashSet::new())),
        [("llm1".into(), 0)]
    );
    let failures = t.rows(SpanFilter::Failures, &HashSet::new());
    assert_eq!(failures.len(), 3);
    assert!(
        failures.iter().all(|r| !r.has_children && r.depth == 0),
        "a flat list has nothing to fold"
    );
    let (left, width) = t.bar(t.span("tool").unwrap()).unwrap();
    assert!((left - 0.4).abs() < 1e-3 && (width - 0.5).abs() < 1e-3);
    let (_, running) = t.bar(t.span("child").unwrap()).unwrap();
    assert!(
        (running - 0.5).abs() < 1e-3,
        "a running span reaches the end"
    );
}

#[test]
fn trace_detail_formatting_matches_web_summary_and_omits_empty_sections() {
    let t = trace();
    assert_eq!(trace_duration(Some(640.0)), "640 ms");
    assert_eq!(trace_duration(Some(2500.0)), "2.50 s");
    assert_eq!(trace_cost(Some(1500.0)), "$0.001500");
    assert!(
        t.summary_line()
            .ends_with(", 10.00 s, 5 spans, 1 LLM calls, 1,000 in / 50 out, $0.001500")
    );
    assert_eq!(row_tokens(t.span("tool").unwrap()), "");
    let sections = detail_sections(t.span("tool").unwrap());
    let titles: Vec<&str> = sections.iter().map(|s| s.0).collect();
    assert_eq!(
        titles,
        ["Timing", "Attribution"],
        "no model values → no Model section"
    );
    let running = detail_sections(t.span("child").unwrap());
    assert!(running[0].1.contains(&("Ended", "—".to_owned())));
    assert!(
        running[0].1.contains(&("Duration", "—".to_owned())),
        "a missing duration reads as missing"
    );
    assert_eq!(detail_blocks(t.span("root").unwrap())[0].0, "Attributes");
}
