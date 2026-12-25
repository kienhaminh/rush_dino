use chrono::{Duration as ChronoDuration, Utc};
use serde_json::{json, Value};
use sqlx::Row;

use super::{purpose_totals, RollupFilter};
use crate::tracing::retention;

struct PurposeSeed<'a> {
    span_id: &'a str,
    trace_id: &'a str,
    day: chrono::NaiveDate,
    kind: &'a str,
    name: &'a str,
    epoch: &'a str,
    status: &'a str,
    attributes: Value,
    tokens: (i64, i64),
    cost: i64,
    pinned: bool,
}

async fn seed_purpose(pool: &sqlx::SqlitePool, seed: PurposeSeed<'_>) {
    let started = format!("{}T12:00:00+00:00", seed.day);
    sqlx::query(
        "INSERT INTO trace_spans (span_id, trace_id, parent_span_id, kind, name, status, failure_class, \
         epoch_id, attributes_json, model, retention_pin, prompt_tokens, completion_tokens, \
         cost_micro_usd, duration_ms, started_at, ended_at, created_at) \
         VALUES (?1, ?2, 'root', ?3, ?4, ?5, CASE WHEN ?5 = 'error' THEN 'provider_error' END, \
         ?6, ?7, 'gpt-6.2-astra', ?8, ?9, ?10, ?11, 10, ?12, ?12, ?12)",
    )
    .bind(seed.span_id)
    .bind(seed.trace_id)
    .bind(seed.kind)
    .bind(seed.name)
    .bind(seed.status)
    .bind(seed.epoch)
    .bind(seed.attributes.to_string())
    .bind(i64::from(seed.pinned))
    .bind(seed.tokens.0)
    .bind(seed.tokens.1)
    .bind(seed.cost)
    .bind(started)
    .execute(pool)
    .await
    .expect("seed span");
}

fn llm_attributes(purpose: &str, history: i64) -> Value {
    json!({
        "purpose": purpose,
        "breakdownScaled": true,
        "promptBreakdown": {
            "l1Static": 100, "l2Slow": 50, "l3Fast": 0, "skillIndex": 20, "agentIndex": 5,
            "toolDefinitions": {"total": 300, "top": [{"name": "web_fetch", "tokens": 80}]},
            "history": history, "ephemeralContext": 0, "toolResults": 25, "unattributed": 8,
        },
    })
}

#[tokio::test]
async fn purpose_totals_survive_retention_without_double_counting() {
    let home = tempfile::tempdir().expect("temp home");
    let pool = rushdino_common::test_db::file_pool(&home.path().join("trace.db"))
        .await
        .expect("pool");
    let now = Utc::now();
    let old = (now - ChronoDuration::days(40)).date_naive();
    let older = (now - ChronoDuration::days(41)).date_naive();
    let today = now.date_naive();
    let base = PurposeSeed {
        span_id: "",
        trace_id: "turn-a",
        day: old,
        kind: "llm_call",
        name: "llm_call",
        epoch: "epoch-1",
        status: "ok",
        attributes: Value::Null,
        tokens: (1_000, 50),
        cost: 120,
        pinned: false,
    };
    let seeds = vec![
        PurposeSeed {
            span_id: "e1-chat-1",
            attributes: llm_attributes("chat", 400),
            ..base
        },
        PurposeSeed {
            span_id: "e1-chat-2",
            day: older,
            trace_id: "turn-b",
            attributes: llm_attributes("chat", 600),
            ..base
        },
        PurposeSeed {
            span_id: "e1-compaction",
            status: "error",
            attributes: llm_attributes("compaction", 900),
            ..base
        },
        PurposeSeed {
            span_id: "e2-chat-pinned",
            trace_id: "turn-c",
            epoch: "epoch-2",
            attributes: llm_attributes("chat", 700),
            pinned: true,
            ..base
        },
        PurposeSeed {
            span_id: "e2-tool-loop",
            trace_id: "turn-c",
            epoch: "epoch-2",
            attributes: llm_attributes("tool_loop", 800),
            ..base
        },
        PurposeSeed {
            span_id: "e2-fetch",
            trace_id: "turn-c",
            epoch: "epoch-2",
            kind: "tool_call",
            name: "web_fetch",
            attributes: json!({"resultBytes": 48_000, "resultTokens": 12_000}),
            tokens: (0, 0),
            cost: 0,
            ..base
        },
        PurposeSeed {
            span_id: "e2-chat-today",
            trace_id: "turn-d",
            day: today,
            epoch: "epoch-2",
            attributes: llm_attributes("chat", 100),
            ..base
        },
    ];
    for s in seeds {
        seed_purpose(&pool, s).await;
    }

    let filter = RollupFilter::default();
    let before = purpose_totals(&pool, &filter).await.expect("totals");
    let first = retention::run(&pool, 30, now).await.expect("retention");
    assert_eq!(first.spans_deleted, 5, "{first:?}");
    let remaining: Vec<String> =
        sqlx::query_scalar("SELECT span_id FROM trace_spans ORDER BY span_id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(remaining, vec!["e2-chat-pinned", "e2-chat-today"]);
    let after = purpose_totals(&pool, &filter).await.expect("totals");
    assert_eq!(after, before, "totals changed when detailed spans expired");

    let rollup_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM trace_purpose_rollups")
        .fetch_one(&pool)
        .await
        .unwrap();
    let second = retention::run(&pool, 30, now)
        .await
        .expect("second retention");
    assert!(second.days_rolled_up.is_empty(), "{second:?}");
    let rerun = purpose_totals(&pool, &filter).await.expect("totals");
    assert_eq!(rerun, before, "rerun double counted");
    let rows_again: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM trace_purpose_rollups")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows_again, rollup_rows);

    let find = |epoch: &str, purpose: &str| {
        after
            .iter()
            .find(|t| t.epoch_id == epoch && t.purpose == purpose)
            .unwrap_or_else(|| panic!("no totals for {epoch}/{purpose}: {after:#?}"))
    };
    let e1_chat = find("epoch-1", "chat");
    assert_eq!(e1_chat.call_count, 2);
    assert_eq!(e1_chat.turn_count, 2);
    assert_eq!(e1_chat.prompt_tokens, 2_000);
    assert_eq!(e1_chat.prompt_breakdown["history"], 1_000);
    assert_eq!(e1_chat.prompt_breakdown["toolDefinitions"], 600);
    let e1_compaction = find("epoch-1", "compaction");
    assert_eq!(e1_compaction.failure_count, 1);
    assert_eq!(e1_compaction.failures_by_class["provider_error"], 1);
    let e2_chat = find("epoch-2", "chat");
    assert_eq!(
        e2_chat.call_count, 2,
        "pinned and today's call count once each"
    );
    assert_eq!(e2_chat.prompt_breakdown["history"], 800);
    assert_eq!(find("epoch-2", "tool_loop").call_count, 1);
    let fetch = find("epoch-2", "web_fetch");
    assert_eq!(
        (fetch.kind.as_str(), fetch.result_bytes),
        ("tool_call", 48_000)
    );
}

struct RetentionSeed<'a> {
    span_id: &'a str,
    day: chrono::NaiveDate,
    kind: &'a str,
    status: &'a str,
    failure_class: Option<&'a str>,
    agent_id: Option<&'a str>,
    tokens: (i64, i64, i64),
    cost: i64,
    duration_ms: i64,
    pinned: bool,
}

async fn seed_retention(pool: &sqlx::SqlitePool, seed: RetentionSeed<'_>) {
    let started = format!("{}T12:00:00+00:00", seed.day);
    sqlx::query(
        "INSERT INTO trace_spans (span_id, trace_id, parent_span_id, kind, name, status, failure_class, \
         agent_id, model, retention_pin, prompt_tokens, completion_tokens, cache_read_tokens, \
         cost_micro_usd, duration_ms, started_at, ended_at, created_at) \
         VALUES (?1, ?2, NULL, ?3, ?3, ?4, ?5, ?6, 'gpt-6.2-astra', ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13, ?13)",
    )
    .bind(seed.span_id)
    .bind(format!("trace-{}", seed.span_id))
    .bind(seed.kind)
    .bind(seed.status)
    .bind(seed.failure_class)
    .bind(seed.agent_id)
    .bind(i64::from(seed.pinned))
    .bind(seed.tokens.0)
    .bind(seed.tokens.1)
    .bind(seed.tokens.2)
    .bind(seed.cost)
    .bind(seed.duration_ms)
    .bind(started)
    .execute(pool)
    .await
    .expect("seed span");
}

async fn aggregates(pool: &sqlx::SqlitePool) -> Vec<Value> {
    sqlx::query("SELECT * FROM trace_daily_aggregates ORDER BY day, agent_id, kind")
        .fetch_all(pool)
        .await
        .expect("aggregates")
        .iter()
        .map(|row| {
            json!({
                "day": row.get::<String, _>("day"),
                "agentId": row.get::<String, _>("agent_id"),
                "model": row.get::<String, _>("model"),
                "kind": row.get::<String, _>("kind"),
                "spanCount": row.get::<i64, _>("span_count"),
                "failureCount": row.get::<i64, _>("failure_count"),
                "failuresByClass": serde_json::from_str::<Value>(&row.get::<String, _>("failures_by_class_json")).unwrap(),
                "promptTokens": row.get::<i64, _>("prompt_tokens"),
                "completionTokens": row.get::<i64, _>("completion_tokens"),
                "cacheReadTokens": row.get::<i64, _>("cache_read_tokens"),
                "costMicroUsd": row.get::<i64, _>("cost_micro_usd"),
                "p50": row.get::<Option<i64>, _>("latency_p50_ms"),
                "p95": row.get::<Option<i64>, _>("latency_p95_ms"),
                "p99": row.get::<Option<i64>, _>("latency_p99_ms"),
            })
        })
        .collect()
}

async fn span_ids(pool: &sqlx::SqlitePool) -> Vec<String> {
    sqlx::query_scalar("SELECT span_id FROM trace_spans ORDER BY span_id")
        .fetch_all(pool)
        .await
        .expect("span ids")
}

#[tokio::test]
async fn retention_rolls_up_old_spans_and_keeps_pinned_ones() {
    let home = tempfile::tempdir().expect("temp home");
    let pool = rushdino_common::test_db::file_pool(&home.path().join("trace.db"))
        .await
        .expect("pool");

    let now = Utc::now();
    let old = (now - ChronoDuration::days(40)).date_naive();
    let recent = (now - ChronoDuration::days(2)).date_naive();
    let today = now.date_naive();
    let base = RetentionSeed {
        span_id: "",
        day: old,
        kind: "llm_call",
        status: "ok",
        failure_class: None,
        agent_id: None,
        tokens: (0, 0, 0),
        cost: 0,
        duration_ms: 0,
        pinned: false,
    };
    for (i, duration) in [100, 200, 300, 400].into_iter().enumerate() {
        seed_retention(
            &pool,
            RetentionSeed {
                span_id: ["old-llm-1", "old-llm-2", "old-llm-3", "old-llm-4"][i],
                tokens: (1_000, 100, 500),
                cost: 250,
                duration_ms: duration,
                ..base
            },
        )
        .await;
    }
    seed_retention(
        &pool,
        RetentionSeed {
            span_id: "old-llm-failed",
            status: "error",
            failure_class: Some("provider_error"),
            duration_ms: 1_000,
            ..base
        },
    )
    .await;
    seed_retention(
        &pool,
        RetentionSeed {
            span_id: "old-tool-pinned",
            kind: "tool_call",
            status: "error",
            failure_class: Some("tool_error"),
            agent_id: Some("researcher"),
            duration_ms: 50,
            pinned: true,
            ..base
        },
    )
    .await;
    seed_retention(
        &pool,
        RetentionSeed {
            span_id: "recent-attempt",
            day: recent,
            kind: "node_attempt",
            status: "error",
            failure_class: Some("timeout"),
            agent_id: Some("researcher"),
            duration_ms: 60_000,
            ..base
        },
    )
    .await;
    seed_retention(
        &pool,
        RetentionSeed {
            span_id: "today-llm",
            day: today,
            tokens: (10, 1, 0),
            duration_ms: 5,
            ..base
        },
    )
    .await;

    let first = retention::run(&pool, 30, now).await.expect("retention");
    let after_first = aggregates(&pool).await;
    let remaining = span_ids(&pool).await;

    assert_eq!(first.spans_deleted, 5, "{first:?}");
    assert_eq!(
        remaining,
        vec!["old-tool-pinned", "recent-attempt", "today-llm"],
        "old unpinned spans are gone, pinned and recent remain"
    );
    assert_eq!(after_first.len(), 3, "{after_first:#?}");

    let old_llm = &after_first[0];
    assert_eq!(old_llm["day"], old.to_string());
    assert_eq!(old_llm["kind"], "llm_call");
    assert_eq!(old_llm["agentId"], "");
    assert_eq!(old_llm["model"], "gpt-6.2-astra");
    assert_eq!(old_llm["spanCount"], 5);
    assert_eq!(old_llm["failureCount"], 1);
    assert_eq!(old_llm["failuresByClass"], json!({"provider_error": 1}));
    assert_eq!(old_llm["promptTokens"], 4_000);
    assert_eq!(old_llm["completionTokens"], 400);
    assert_eq!(old_llm["cacheReadTokens"], 2_000);
    assert_eq!(old_llm["costMicroUsd"], 1_000);
    assert_eq!(old_llm["p50"], 300);
    assert_eq!(old_llm["p95"], 1_000);
    assert_eq!(old_llm["p99"], 1_000);

    let old_tool = &after_first[1];
    assert_eq!(old_tool["day"], old.to_string());
    assert_eq!(old_tool["agentId"], "researcher");
    assert_eq!(old_tool["kind"], "tool_call");
    assert_eq!(old_tool["failuresByClass"], json!({"tool_error": 1}));

    let recent_attempt = &after_first[2];
    assert_eq!(recent_attempt["day"], recent.to_string());
    assert_eq!(recent_attempt["kind"], "node_attempt");
    assert_eq!(recent_attempt["failuresByClass"], json!({"timeout": 1}));
    assert!(
        after_first
            .iter()
            .all(|row| row["day"] != today.to_string()),
        "today is not complete and must not be rolled up"
    );

    let second = retention::run(&pool, 30, now)
        .await
        .expect("second retention");
    assert_eq!(second.spans_deleted, 0, "{second:?}");
    assert!(second.days_rolled_up.is_empty(), "{second:?}");
    assert_eq!(
        aggregates(&pool).await,
        after_first,
        "rerun must not double count"
    );
    assert_eq!(span_ids(&pool).await, remaining);
}
