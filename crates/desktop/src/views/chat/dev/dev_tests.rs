use std::collections::HashSet;

use chrono::{TimeZone, Utc};
use serde_json::json;

use super::model::{
    ContextSnapshot, HostMetrics, SpanFilter, StatusFilter, TimeFilter, TraceDetail, TraceScope,
    activity_on_screen, compact, compact_blocked, context_reading, context_span, detail_blocks,
    detail_refresh_ms, detail_sections, format_section, host_error_line, host_summary,
    live_metrics, pager_label, row_tokens, trace_cost, trace_duration, traces_path,
};
use crate::models::ConversationMetrics;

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
fn routes_carry_the_web_filters() {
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
fn a_failed_trace_points_at_its_root_cause() {
    let t = trace();
    assert_eq!(
        t.failure_path(),
        ["root", "tool"],
        "causedBySpanId wins over the first failed child"
    );
    assert_eq!(t.default_selection().as_deref(), Some("tool"));
    assert_eq!(
        t.failure_link().as_deref(),
        Some("Failed at tool_call “bash” · exit_1")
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
fn rows_follow_the_tree_and_filters() {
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
fn values_read_like_the_web_and_missing_stays_missing() {
    let t = trace();
    assert_eq!(trace_duration(Some(640.0)), "640 ms");
    assert_eq!(trace_duration(Some(2500.0)), "2.50 s");
    assert_eq!(trace_cost(Some(1500.0)), "$0.001500");
    assert!(
        t.summary_line()
            .ends_with("· 10.00 s · 5 spans · 1 LLM calls · 1,000 in / 50 out · $0.001500")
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

fn metrics(context: Option<i64>, limit: Option<i64>) -> ConversationMetrics {
    serde_json::from_value(json!({ "provider": "codex", "model": "gpt", "promptTokens": 1000, "completionTokens": 50, "cacheReadTokens": 600,
        "contextTokens": context, "limitTokens": limit, "measuredAt": "2026-12-01T10:00:10Z" }))
    .unwrap()
}

#[test]
fn context_reads_the_primary_call_and_its_parts() {
    let t = trace();
    let m = metrics(Some(1050), Some(1200));
    let span = context_span(&t, "c1", Some(&m)).expect("the chat call");
    assert_eq!(span.span_id, "llm1");
    assert!(context_span(&t, "other", Some(&m)).is_none());
    let r = context_reading(Some(&m), Some(span));
    assert_eq!(r.title(), "87.5% used");
    assert_eq!(r.amount(), "1.1K / 1.2K");
    assert_eq!(r.cache_line(), "60.0% cached");
    assert_eq!(
        r.parts.unwrap()[3],
        200.0,
        "tool definitions read their total"
    );
    let rows = r.rows();
    assert_eq!(rows.len(), 9);
    assert_eq!(rows[8].0, "Free space");
    assert_eq!(rows[8].2, "150");
    assert_eq!(compact_blocked(false, r.share()), None);
    assert_eq!(
        compact_blocked(true, r.share()),
        Some("Wait for the current run to finish")
    );

    // Without a limit: no share, no meter, no free space; a scaled breakdown that does not
    // add up falls back to one row.
    let mut off = t.clone();
    off.spans[1].prompt_tokens = Some(5000.0);
    let r = context_reading(Some(&metrics(None, None)), context_span(&off, "c1", None));
    assert_eq!(r.title(), "Recorded context");
    assert!(r.parts.is_none() && r.segments().is_none());
    assert_eq!(r.rows().len(), 1);
    assert_eq!(
        compact_blocked(false, r.share()),
        Some("Available when context usage exceeds 75%")
    );

    let nothing = context_reading(None, None);
    assert_eq!(
        (nothing.title().as_str(), nothing.amount().as_str()),
        ("Context unavailable", "—")
    );
}

#[test]
fn metrics_from_before_a_compaction_do_not_count() {
    let mut m = metrics(Some(10), Some(100));
    assert!(live_metrics(Some(&m)).is_some());
    m.compacted_at = Some("2026-12-01T10:00:11Z".into());
    assert!(live_metrics(Some(&m)).is_none());
    m.compacted_at = Some("2026-12-01T11:00:09+02:00".into());
    assert!(
        live_metrics(Some(&m)).is_some(),
        "times compare as instants, not as text"
    );
    m.measured_at = None;
    assert!(
        live_metrics(Some(&m)).is_none(),
        "an unmeasured reading after a compaction does not count"
    );
}

#[test]
fn snapshot_sections_format_by_kind() {
    let s: ContextSnapshot = serde_json::from_value(
        json!({ "sections": [{ "label": "Messages", "content": "x", "truncated": true }] }),
    )
    .unwrap();
    assert!(s.sections[0].truncated);
    let blocks = format_section(
        "Messages",
        "User\n\nhello\n\nAssistant\n\n```\nUser\n\n```\nhi\n{\"a\":1}",
    );
    assert_eq!(blocks.len(), 2, "a role line inside a fence does not split");
    assert_eq!(blocks[0].heading.as_deref(), Some("User"));
    assert!(
        blocks[1].body.contains("\"a\": 1"),
        "a standalone JSON line is pretty-printed"
    );
    // The web sample: each tool is a name line, a description and its schema line.
    let tools = format_section(
        "Tool definitions",
        "bash\nRun a command.\n{\"type\":\"object\"}\nfile_read\nRead a file.\nSecond line.\n{}",
    );
    assert_eq!(
        tools.iter().map(|b| b.heading.clone()).collect::<Vec<_>>(),
        [Some("bash".into()), Some("file_read".into())]
    );
    assert_eq!(tools[1].body, "Read a file.\nSecond line.");
    assert_eq!(
        tools[0].schema.as_deref(),
        Some("{\n  \"type\": \"object\"\n}")
    );
    assert_eq!(
        format_section("System prompt", "{\"k\":[1]}")[0].body,
        "{\n  \"k\": [\n    1\n  ]\n}"
    );
    assert_eq!(compact(1_250_000.0), "1.3M");
}

#[test]
fn host_activity_reads_and_keeps_the_last_sample() {
    let h: HostMetrics = serde_json::from_value(
        json!({ "cpuUsagePercent": 12.34, "memoryUsedBytes": 8589934592u64,
        "memoryTotalBytes": 17179869184u64, "swapUsedBytes": null, "uptimeSecs": 90061 }),
    )
    .unwrap();
    let rows = h.rows();
    assert_eq!(rows[0].1, "12.3%");
    assert_eq!(rows[1].1, "8.0 / 16.0 GiB");
    assert_eq!(rows[1].2, Some(0.5));
    assert_eq!((rows[2].1.as_str(), rows[2].2), ("Unavailable", None));
    assert_eq!(h.uptime(), "1d 1h 1m");
    assert_eq!(
        HostMetrics {
            uptime_secs: Some(3660.0),
            ..Default::default()
        }
        .uptime(),
        "1h 1m"
    );
    assert_eq!(
        host_error_line(true),
        "Showing the last sample. Host metrics unavailable."
    );
    assert_eq!(host_summary(true, true), "Offline");
}

#[test]
fn activity_polls_only_while_on_screen() {
    assert!(activity_on_screen(true, true, true, None, true));
    assert!(activity_on_screen(true, true, true, Some("main"), true));
    for hidden in [
        activity_on_screen(false, true, true, None, true),
        activity_on_screen(true, false, true, None, true),
        activity_on_screen(true, true, false, None, true),
        activity_on_screen(true, true, true, Some("writer"), true),
        activity_on_screen(true, true, true, None, false),
    ] {
        assert!(!hidden);
    }
}
