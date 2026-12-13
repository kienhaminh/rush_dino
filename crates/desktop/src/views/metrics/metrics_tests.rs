use serde_json::json;

use super::model::{
    MetricsRange, Overview, PRICE_UNAVAILABLE, UNAVAILABLE, compact, duration, label, metrics_path,
    money, number, percent, priced_cost, token_stack, tz_offset_minutes,
};

fn overview(value: serde_json::Value) -> Overview {
    serde_json::from_value(value).expect("overview parses")
}

fn full() -> Overview {
    overview(json!({
        "range": "7d", "bucketUnit": "day", "since": "2026-11-24T00:00:00Z",
        "totals": {
            "conversations": 12, "messages": 340, "llmCalls": 1200, "promptTokens": 3_400_000,
            "completionTokens": 210_000, "cacheReadTokens": 2_000_000, "totalTokens": 3_610_000,
            "estimatedCostUsd": 41.5, "serviceCostUsd": 1.2, "unpricedServiceRequests": 3,
            "avgTtftMs": 640.0, "avgLatencyMs": 4210.0, "runs": 80, "failedRuns": 4,
            "toolCalls": 900, "toolErrors": 27, "logErrors": 2
        },
        "timeline": [
            { "bucket": "2026-11-30", "llmCalls": 10, "promptTokens": 100, "completionTokens": 20, "cacheReadTokens": 150, "costUsd": 0.2, "avgTtftMs": null, "avgLatencyMs": 900.0, "runs": 1 }
        ],
        "models": [
            { "provider": "a", "model": "small", "totalTokens": 100 },
            { "provider": "b", "model": "big", "totalTokens": 300 }
        ],
        "services": [{ "requests": 10 }],
        "runStates": [{ "label": "completed", "count": 70 }, { "label": "cancelled", "count": 0 }],
        "logLevels": [{ "label": "error", "count": 0 }],
        "cache": { "calls": 1200, "hitRate": 0.59 }
    }))
}

#[test]
fn numbers_read_like_the_web() {
    assert_eq!(number(Some(1234.56)), "1,234.6");
    assert_eq!(number(Some(1_000_000.0)), "1,000,000");
    assert_eq!(compact(Some(3_610_000.0)), "3.6M");
    assert_eq!(compact(Some(950.0)), "950");
    assert_eq!(money(Some(41.5)), "$41.50");
    assert_eq!(money(Some(0.01234)), "$0.0123");
    assert_eq!(money(Some(0.0)), "$0.00");
    assert_eq!(money(Some(0.5)), "$0.50");
    assert_eq!(money(Some(0.1234)), "$0.1234");
    assert_eq!(money(Some(1234.5)), "$1,234.50");
    assert_eq!(
        compact(Some(999_950.0)),
        "1M",
        "rounding up moves to the next unit"
    );
    assert_eq!(compact(Some(999.96)), "1K");
    assert_eq!(percent(Some(0.03)), "3%");
    assert_eq!(duration(Some(640.4)), "640 ms");
    assert_eq!(duration(Some(4210.0)), "4.2 s");
    assert_eq!(label("failed_runs"), "Failed Runs");
    assert_eq!(label("toolCalls"), "Tool Calls");
}

#[test]
fn a_missing_value_is_unavailable_never_zero() {
    for text in [
        number(None),
        compact(None),
        money(None),
        percent(None),
        duration(None),
    ] {
        assert_eq!(text, UNAVAILABLE);
    }
    let sparse = overview(json!({ "bucketUnit": "day", "totals": { "runs": 0 } }));
    let kpis = sparse.kpis();
    assert_eq!(kpis[0].value, UNAVAILABLE, "tokens not sent");
    assert_eq!(kpis[1].value, UNAVAILABLE, "cost not sent");
    assert_eq!(kpis[3].value, "0", "a sent zero stays zero");
    let secondary = sparse.secondary();
    assert_eq!(secondary[0].1, UNAVAILABLE);
    assert_eq!(secondary[1].2, None, "no error share without tool calls");
}

#[test]
fn a_cost_with_no_priced_request_says_so() {
    assert_eq!(priced_cost(Some(0.0), Some(4.0), 4.0).0, PRICE_UNAVAILABLE);
    let (value, note) = priced_cost(Some(1.2), Some(3.0), 10.0);
    assert_eq!(value, "$1.20");
    assert_eq!(note.as_deref(), Some("3 unpriced"));
    assert_eq!(
        priced_cost(Some(0.0), Some(0.0), 0.0),
        ("$0.00".to_owned(), None)
    );
}

#[test]
fn headline_figures_follow_the_web() {
    let data = full();
    let kpis = data.kpis();
    assert_eq!(kpis[0].value, "3.6M");
    assert_eq!(kpis[0].detail.as_deref(), Some("3.4M in · 210K out"));
    assert_eq!(
        kpis[1].detail.as_deref(),
        Some("LLM + tools · 3 unpriced tool requests")
    );
    assert_eq!(kpis[2].detail.as_deref(), Some("Cache hit 59%"));
    assert_eq!(kpis[3].detail.as_deref(), Some("4 failed"));
    assert_eq!(data.secondary()[1].2.as_deref(), Some("3% errors"));

    let mut no_cache = data.clone();
    no_cache.cache.calls = Some(0.0);
    assert_eq!(no_cache.kpis()[2].detail.as_deref(), Some("Cache hit —"));
}

#[test]
fn usage_weights_by_turn_and_keeps_service_cost_out_of_bot_rows() {
    let data = overview(json!({
        "totals": {"totalTokens": 1600, "estimatedCostUsd": 2.8, "serviceCostUsd": 0.3},
        "bots": [
            {"agentId": "a", "totalTokens": 400, "turns": 1, "costUsd": 1.5},
            {"agentId": "b", "totalTokens": 1200, "turns": 6, "costUsd": 1.0}
        ]
    }));
    let rows = data.by_consumption();
    assert_eq!(rows[0].agent_id, "b");
    assert_eq!(rows[0].tokens_per_turn(), Some(200.0));
    assert_eq!(rows[0].cost_usd, Some(1.0));
    let figures = data.plain_kpis();
    assert_eq!(
        figures.iter().map(|k| k.value.as_str()).collect::<Vec<_>>(),
        ["1.6K", "228.6", "$2.80"]
    );
    assert_eq!(figures[2].detail.as_deref(), Some("Includes tools"));
}

#[test]
fn missing_bot_coverage_never_becomes_free_usage_or_a_partial_average() {
    let legacy = full();
    assert_eq!(legacy.plain_kpis()[1].value, UNAVAILABLE);
    for turns in [None, Some(0)] {
        let data = overview(json!({
            "totals": {"totalTokens": 100, "estimatedCostUsd": 0},
            "bots": [{"agentId": "", "totalTokens": 100, "turns": turns, "costUsd": null}]
        }));
        assert_eq!(data.bots[0].tokens_per_turn(), None);
        let figures = data.plain_kpis();
        assert_eq!(figures[1].value, UNAVAILABLE);
        assert_eq!(figures[2].value, UNAVAILABLE);
    }
}

#[test]
fn sections_show_only_what_was_measured() {
    let data = full();
    assert!(data.has_token_timeline() && data.has_latency_timeline());
    assert_eq!(data.bucket_labels(), ["11-30"]);
    let empty = overview(
        json!({ "bucketUnit": "hour", "totals": { "totalTokens": 0 },
        "timeline": [{ "bucket": "2026-11-30T14:00", "promptTokens": 0 }] }),
    );
    assert!(!empty.has_token_measurements() && !empty.has_latency_measurements());
    assert_eq!(empty.bucket_labels(), ["14:00"]);
    assert!(
        empty.kpis().iter().all(|k| k.values.is_empty()),
        "no sparkline of zeros"
    );
    let summary_only = overview(json!({ "totals": { "totalTokens": 5 } }));
    assert!(summary_only.has_token_measurements() && !summary_only.has_token_timeline());
}

#[test]
fn models_rank_by_tokens_and_zero_counts_hide() {
    let data = full();
    let top = data.top_models();
    assert_eq!(top[0].0.model, "big");
    assert_eq!(top[0].1, Some(0.75));
    let groups = data.state_groups();
    assert_eq!(groups.len(), 1, "log levels were all zero");
    assert_eq!(groups[0].1.len(), 1);
}

#[test]
fn cached_input_never_exceeds_input() {
    assert_eq!(token_stack(&full().timeline[0]), [100.0, 0.0, 20.0]);
}

#[test]
fn the_route_carries_range_and_minutes_east() {
    assert_eq!(MetricsRange::default(), MetricsRange::Week);
    assert_eq!(tz_offset_minutes(7 * 3600), 420, "UTC+7 is 420 east");
    assert_eq!(tz_offset_minutes(-5 * 3600), -300);
    assert_eq!(
        metrics_path(MetricsRange::Day, 420),
        "/api/metrics?range=24h&tzOffsetMinutes=420"
    );
}

#[test]
fn a_range_change_keeps_figures_until_the_new_answer_lands() {
    use super::model::LoadState;
    let mut state = LoadState::default();
    let first = state.start();
    state.finish(first, Ok(full()));
    // Switch range: the old figures stay on screen while the new read runs.
    let week_to_day = state.start();
    assert!(state.data.is_some() && state.loading);
    // Switch again before it answers: the first switch's answer is dropped.
    let day_to_month = state.start();
    state.finish(week_to_day, Ok(Overview::default()));
    assert_eq!(state.data, Some(full()), "a stale answer never redraws");
    assert!(state.loading);
    state.finish(day_to_month, Err("HTTP 502".into()));
    assert_eq!(
        state.data,
        Some(full()),
        "a failed refresh keeps the figures"
    );
    assert_eq!(state.error.as_deref(), Some("HTTP 502"));
    assert!(!state.loading);
}

#[test]
fn a_tab_reloads_only_for_a_new_request() {
    use super::model::Slot;
    let mut tab: Slot<u8> = Slot::default();
    assert!(
        tab.needs("cache?range=7d", false),
        "never loaded (e.g. Developer mode turned on later)"
    );
    tab.key = "cache?range=7d".into();
    let sent = tab.start();
    tab.finish(sent, Ok(1));
    assert!(
        !tab.needs("cache?range=7d", false),
        "same request keeps what is shown"
    );
    assert!(
        tab.needs("cache?range=30d", false),
        "range changed while the tab was hidden"
    );
    assert!(tab.needs("cache?range=7d", true), "Refresh");
    let sent = tab.start();
    tab.finish(sent, Err("HTTP 500".into()));
    assert!(
        !tab.needs("cache?range=7d", false),
        "a failed read waits for Try again"
    );
}

#[test]
fn a_first_load_failure_has_no_figures() {
    use super::model::LoadState;
    let mut state = LoadState::default();
    let sent = state.start();
    state.finish(sent, Err("HTTP 500".into()));
    assert!(state.data.is_none());
    assert_eq!(state.error.as_deref(), Some("HTTP 500"));
}

#[test]
fn chart_axes_and_hover_cards_read_values() {
    use super::model::{latency_tooltip, nice_max, token_tooltip};
    assert_eq!(nice_max(0.0), 1.0);
    assert_eq!(nice_max(830.0), 1000.0);
    assert_eq!(nice_max(1_700_000.0), 2_000_000.0);
    assert_eq!(nice_max(4.2), 5.0);
    let b = &full().timeline[0];
    assert_eq!(
        token_tooltip("11-30", b),
        "11-30\nCached input 100\nInput 0\nOutput 20"
    );
    assert_eq!(
        latency_tooltip("11-30", b),
        "11-30\nFull response 900 ms\nFirst token —"
    );
}

#[test]
fn metrics_observe_reloads_on_reentry_and_generation_change_without_spam() {
    use super::should_reload_on_metrics_observe;

    // Initial open triggers reload.
    assert!(should_reload_on_metrics_observe(true, false, true, false));

    // Staying visible does NOT re-trigger on unrelated AppState notifications.
    assert!(!should_reload_on_metrics_observe(true, true, false, false));

    // Leaving and re-entering triggers a fresh reload even though needs_load is false.
    assert!(should_reload_on_metrics_observe(true, false, false, false));

    // Connection generation change resets needs_load to true and reloads even while visible.
    assert!(should_reload_on_metrics_observe(true, true, true, false));

    // In-flight loading suppresses duplicate reloads.
    assert!(!should_reload_on_metrics_observe(true, false, false, true));
    assert!(!should_reload_on_metrics_observe(true, true, true, true));

    // Hidden panel never triggers reload.
    assert!(!should_reload_on_metrics_observe(false, false, true, false));
    assert!(!should_reload_on_metrics_observe(false, true, false, false));
}

#[test]
fn stale_tab_slots_re_fetch_on_revisit_while_preserving_figures() {
    use super::tabs::TabsState;

    let mut tabs = TabsState::default();
    tabs.breakdown.key = "/api/metrics/groups?since=2026-11-24&groupBy=model".into();
    let sent = tabs.breakdown.start();
    tabs.breakdown.finish(sent, Ok(Default::default()));
    assert!(!tabs.breakdown.needs(&tabs.breakdown.key, false));

    // Revisiting Metrics marks cached tabs stale without wiping existing data or keys.
    tabs.mark_stale();
    assert!(tabs.breakdown.data.is_some());
    assert!(tabs.breakdown.needs(&tabs.breakdown.key, false));

    // Starting the refresh clears `stale` and keeps in-flight loading guarded.
    let retry_sent = tabs.breakdown.start();
    assert!(!tabs.breakdown.stale);
    assert!(!tabs.breakdown.needs(&tabs.breakdown.key, false));

    // If that refresh fails, it does not loop on subsequent notifications.
    tabs.breakdown.finish(retry_sent, Err("HTTP 500".into()));
    assert!(!tabs.breakdown.needs(&tabs.breakdown.key, false));
}
