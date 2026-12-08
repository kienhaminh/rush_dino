use serde_json::json;

use super::analysis::{
    BottlenecksResponse, Change, CohortFilter, CompareResponse, Dimension, GroupBy, MetricsTab,
    PromptCacheReport, bottlenecks_path, cache_path, compare_path, compare_ready, compare_rows,
    group_label, groups_path, has_breakdown, prompt_totals, short_id, visible_tab,
};
use super::model::MetricsRange;
use super::tools::{
    BubbleScale, OptimizationTool, ToolActivity, ToolGroup, activity_kpis, activity_label,
    bucket_covered, cell_available, error_rate, filter_tools, heatmap_cell, heatmap_dates,
    intensity, no_calls_line, quality, rate_tone, tool_options, zone_label,
};

#[test]
fn hidden_tabs_fall_back_to_overview() {
    assert_eq!(visible_tab(MetricsTab::Compare, true), MetricsTab::Compare);
    assert_eq!(
        visible_tab(MetricsTab::Compare, false),
        MetricsTab::Overview,
        "Developer mode off"
    );
}

#[test]
fn analysis_routes_escape_their_values() {
    let from = "2026-11-24T00:00:00+07:00";
    assert_eq!(
        groups_path(from, "day"),
        "/api/metrics/compare?from=2026-11-24T00%3A00%3A00%2B07%3A00&groupBy=day"
    );
    assert_eq!(bottlenecks_path("x"), "/api/metrics/bottlenecks?from=x");
    let a = CohortFilter {
        model: "gpt 6".into(),
        ..Default::default()
    };
    let path = compare_path("x", &a, &CohortFilter::default());
    assert!(path.contains("a.model=gpt%206&a.botId=&a.purpose=&b.model=&b.botId=&b.purpose="));
    assert_eq!(
        cache_path(MetricsRange::Week, 420, ""),
        "/api/metrics/prompt-cache?range=7d&tzOffsetMinutes=420"
    );
    assert!(
        cache_path(MetricsRange::Day, -300, "c1")
            .ends_with("tzOffsetMinutes=-300&conversationId=c1")
    );
}

#[test]
fn compare_waits_for_a_filter_and_marks_changes() {
    let mut a = CohortFilter::default();
    assert!(!compare_ready(&a, &CohortFilter::default()));
    a.set(Dimension::Agent, "main".into());
    assert!(compare_ready(&a, &CohortFilter::default()));
    assert_eq!(
        Dimension::Purpose.value_label("background_task"),
        "Background Task"
    );

    let r: CompareResponse = serde_json::from_value(json!({
        "a": { "figures": { "calls": 10, "turns": 4, "tokensPerTurn": { "prompt": 1000.0 },
            "cacheHitRate": 0.5, "costPerTurnMicroUsd": 20000, "latencyP50Ms": null,
            "meanPromptBreakdown": { "history": 300.0 } } },
        "b": { "figures": { "calls": 8, "turns": 4, "tokensPerTurn": { "prompt": 800.0 },
            "cacheHitRate": 0.4, "costPerTurnMicroUsd": 30000,
            "meanPromptBreakdown": { "history": 200.0 } } },
        "delta": { "calls": -2, "turns": 0, "tokensPerTurn": { "prompt": -200.0 },
            "cacheHitRate": -0.1, "costPerTurnMicroUsd": 10000, "meanPromptBreakdown": {} }
    }))
    .unwrap();
    let rows = compare_rows(
        &r.a.unwrap().figures,
        &r.b.unwrap().figures,
        &r.delta.unwrap(),
    );
    let row = |l: &str| rows.iter().find(|r| r.label == l).unwrap().clone();
    assert_eq!(row("Turns").delta, "0");
    assert_eq!(row("Turns").change, Change::Neutral);
    assert_eq!(row("Prompt / turn").delta, "−200");
    assert_eq!(
        row("Prompt / turn").change,
        Change::Better,
        "fewer prompt tokens is better"
    );
    assert_eq!(row("Cache hit rate").delta, "−10 pp");
    assert_eq!(row("Cache hit rate").change, Change::Worse);
    assert_eq!(row("Cost / turn").a, "$0.02");
    assert_eq!(row("Cost / turn").delta, "+$0.01");
    assert_eq!(row("Latency p50").a, "—", "not measured, not zero");
    assert_eq!(row("History / call").delta, "−100", "falls back to B − A");
    assert_eq!(
        row("L1 static / call").a,
        "0",
        "a recorded breakdown without the part is zero"
    );
}

#[test]
fn breakdown_totals_multiply_means_by_calls() {
    let r: CompareResponse = serde_json::from_value(json!({ "groups": [
        { "key": "2026-11-30", "figures": { "calls": 2, "meanPromptBreakdown": { "history": 100.0 } } },
        { "key": null, "figures": { "calls": 3, "meanPromptBreakdown": { "history": 10.0, "l1Static": 5.0 } } }
    ] }))
    .unwrap();
    let groups = r.groups.unwrap();
    assert!(has_breakdown(&groups));
    let totals = prompt_totals(&groups);
    assert_eq!(totals[0], 15.0, "L1 static");
    assert_eq!(totals[4], 230.0, "History");
    assert_eq!(
        group_label(groups[0].key.as_deref(), GroupBy::Day),
        "Nov 30"
    );
    assert_eq!(group_label(None, GroupBy::Agent), "Unattributed");
    assert!(!has_breakdown(&[]));
}

#[test]
fn bottlenecks_read_like_the_web() {
    let r: BottlenecksResponse = serde_json::from_value(json!({
        "promptParts": [{ "part": "toolResults", "tokens": 12000, "share": 0.25, "within": "history", "traceIds": ["p1", "p2"] }],
        "tools": [{ "name": "bash", "calls": 3, "resultTokens": 9000, "meanResultTokens": 3000, "carriedTokens": 18000 }],
        "skills": { "note": "Index cost is per call.", "items": [] },
        "cacheBreaks": [{ "conversationId": "conversation-0123456789", "botId": "main", "breaks": 2, "cacheWriteTokensAfter": 5000 }],
        "loops": [{ "traceId": "t1", "conversationId": null, "botId": null, "llmCalls": 30, "toolCalls": 29, "totalTokens": 900000 }]
    }))
    .unwrap();
    let s = r.sections();
    assert_eq!(
        s[0].rows[0],
        (
            "Tool results (in History)".to_owned(),
            "12K tokens · 25% of prompt".to_owned()
        )
    );
    assert_eq!(
        s[1].rows[0].1,
        "3 calls · 9K result tokens (mean 3K) · 18K re-sent later"
    );
    assert!(s[2].rows.is_empty() && s[2].note.as_deref() == Some("Index cost is per call."));
    assert_eq!(short_id("conversation-0123456789"), "conversation…");
    assert_eq!(s[3].rows[0].0, "Conversation conversation… · main");
    assert_eq!(s[4].rows[0].0, "Long turn");
    assert_eq!(
        s[4].traces,
        [Some("t1".to_owned())],
        "a loop opens its trace"
    );
    assert_eq!(
        s[0].traces,
        [Some("p1".to_owned())],
        "a prompt part opens its first sample"
    );
    assert_eq!(s[1].traces, [None], "a tool without samples opens nothing");
    assert!(s[2].traces.is_empty(), "skills open no trace");
}

#[test]
fn cache_lines_say_what_was_reported() {
    let r: PromptCacheReport = serde_json::from_value(json!({
        "points": [{ "callIndex": 12, "model": "m", "promptTokens": 41000, "cacheReadTokens": null }],
        "summary": { "calls": 20, "reportedCalls": 18, "cacheReadTokens": 300000, "hitRate": 0.6 }
    }))
    .unwrap();
    assert_eq!(
        r.last_call_line().unwrap(),
        "Call 12 · m · 41K input · Cache not reported"
    );
    assert!(
        r.summary_line()
            .starts_with("300K tokens read from cache · Cache reported for 18 of 20")
    );
}

fn activity() -> ToolActivity {
    serde_json::from_value(json!({
        "timeline": [
            { "bucket": "2026-11-29", "succeeded": 0, "failed": 0, "blocked": 0, "running": 0 },
            { "bucket": "2026-11-30", "succeeded": 8, "failed": 1, "blocked": 1, "running": 2 }
        ],
        "hours": [{ "date": "2026-11-30", "hour": 9, "succeeded": 3, "failed": 1, "blocked": 0, "running": 0 }],
        "firstRecordedAt": "2026-11-30T01:00:00Z",
        "until": "2026-11-30T10:30:00Z",
        "tools": ["read", "bash"]
    }))
    .unwrap()
}

#[test]
fn tool_activity_figures_and_coverage() {
    let a = activity();
    let kpis = activity_kpis(&a);
    assert_eq!(kpis[0].0, "12");
    assert_eq!(kpis[1].0, "80%", "8 of 10 finished calls");
    assert_eq!(
        no_calls_line("bash"),
        "No recorded tool calls in this range for bash."
    );
    assert_eq!(tool_options(&a.tools, "zz"), ["bash", "read", "zz"]);
    assert_eq!(zone_label(420), "UTC+07:00");
    assert_eq!(zone_label(-330), "UTC-05:30");
    assert_eq!(
        activity_label("2026-11-30T14:00", MetricsRange::Day),
        "11-30 14:00"
    );
    assert_eq!(activity_label("2026-11-30", MetricsRange::Week), "11-30");
    // UTC+7: the 29th ends 2026-11-29T17:00Z, before recording began → no bar, not zero.
    assert!(!bucket_covered(
        "2026-11-29",
        MetricsRange::Week,
        a.first_recorded_at.as_deref(),
        420
    ));
    assert!(bucket_covered(
        "2026-11-30",
        MetricsRange::Week,
        a.first_recorded_at.as_deref(),
        420
    ));
    assert!(!bucket_covered("2026-11-30", MetricsRange::Week, None, 420));
    assert_eq!(heatmap_dates(&a), ["2026-11-29", "2026-11-30"]);
    assert_eq!(heatmap_cell(&a, "2026-11-30", 9).total(), 4.0);
    assert_eq!(heatmap_cell(&a, "2026-11-30", 3).total(), 0.0);
    assert!(
        cell_available(&a, "2026-11-30", 9, 420),
        "09:00+07 = 02:00Z, after the first record"
    );
    assert!(
        !cell_available(&a, "2026-11-30", 7, 420),
        "07:00+07 ended at 01:00Z"
    );
    assert!(!cell_available(&a, "2026-11-30", 18, 420), "after `until`");
    assert!(
        (intensity(0.0, 10.0) - 0.2).abs() < 1e-6 && (intensity(10.0, 10.0) - 1.0).abs() < 1e-6
    );
}

fn tool(name: &str, calls: f64, failed: f64, p95: Option<f64>) -> OptimizationTool {
    serde_json::from_value(json!({ "name": name, "calls": calls, "succeeded": calls - failed, "failed": failed,
        "blocked": 0, "running": 0, "timedCalls": calls, "p95DurationMs": p95, "totalDurationMs": p95.map(|p| p * calls),
        "quality": [{ "bucket": "2026-11-30", "judged": 4, "irrelevant": 1, "argumentMismatch": 0, "unhelpful": 2 }] }))
    .unwrap()
}

#[test]
fn optimization_filters_scales_and_quality() {
    let all = vec![
        tool("bash", 40.0, 10.0, Some(12_000.0)),
        tool("read", 5.0, 0.0, None),
    ];
    assert_eq!(error_rate(&all[0]), Some(0.25));
    assert_eq!(rate_tone(error_rate(&all[0])), 5);
    assert_eq!(rate_tone(None), 0);
    assert_eq!(filter_tools(&all, ToolGroup::Errors, 1.0).len(), 1);
    assert_eq!(filter_tools(&all, ToolGroup::Slow, 1.0)[0].name, "bash");
    assert_eq!(filter_tools(&all, ToolGroup::Rare, 1.0)[0].name, "read");
    assert!(
        filter_tools(&all, ToolGroup::All, 20.0)
            .iter()
            .all(|t| t.calls >= 20.0)
    );
    let scale = BubbleScale::new(&all);
    assert_eq!(scale.max_calls, 56.0);
    assert_eq!(
        scale.y_max_s, 20.0,
        "12 s × 1.1 rounded up to the magnitude"
    );
    assert_eq!(scale.x_ticks(), [1.0, 5.0, 10.0, 50.0]);
    assert_eq!(scale.radius(None), 3.0);
    let filtered: Vec<&OptimizationTool> = all.iter().collect();
    let (rows, line) = quality(
        &filtered,
        &["2026-11-30".to_owned(), "2026-12-01".to_owned()],
    );
    assert_eq!(rows[0], [Some(25.0), Some(0.0), Some(50.0)]);
    assert_eq!(
        rows[1],
        [None, None, None],
        "unassessed bucket stays unavailable"
    );
    assert_eq!(line, "8/45 assessed · 17.8%");
}
