//! Durable rollups by Epoch and purpose. Spans seeded older than the retention
//! window across two Epochs and two purposes give the same totals from the
//! shared helper before and after retention deletes them; a rerun adds nothing.
//! Writes `trace_purpose_rollups.json` to `$CARGO_TARGET_TMPDIR`.
//!
//! Failure modes this guards:
//! - rollups miss a purpose, Epoch, tool result size, or breakdown part;
//! - a pinned span that outlives retention is counted again from detail;
//! - a rerun of retention rolls the same day twice;
//! - today's spans are rolled up before the day is complete.
use crate::support::server::write_artifact;

use chrono::{Duration as ChronoDuration, Utc};
use rushdino_agent::tracing::rollup::{purpose_totals, RollupFilter};
use serde_json::{json, Value};

struct Seed<'a> {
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

async fn seed(pool: &sqlx::SqlitePool, seed: Seed<'_>) {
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
    let pool = rushdino_common::db::init_pool(&home.path().join("trace.db"))
        .await
        .expect("pool");
    rushdino_common::db::run_migrations(&pool)
        .await
        .expect("migrations");
    let now = Utc::now();
    let old = (now - ChronoDuration::days(40)).date_naive();
    let older = (now - ChronoDuration::days(41)).date_naive();
    let today = now.date_naive();
    let base = Seed {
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
        Seed {
            span_id: "e1-chat-1",
            attributes: llm_attributes("chat", 400),
            ..base
        },
        Seed {
            span_id: "e1-chat-2",
            day: older,
            trace_id: "turn-b",
            attributes: llm_attributes("chat", 600),
            ..base
        },
        Seed {
            span_id: "e1-compaction",
            status: "error",
            attributes: llm_attributes("compaction", 900),
            ..base
        },
        Seed {
            span_id: "e2-chat-pinned",
            trace_id: "turn-c",
            epoch: "epoch-2",
            attributes: llm_attributes("chat", 700),
            pinned: true,
            ..base
        },
        Seed {
            span_id: "e2-tool-loop",
            trace_id: "turn-c",
            epoch: "epoch-2",
            attributes: llm_attributes("tool_loop", 800),
            ..base
        },
        Seed {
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
        Seed {
            span_id: "e2-chat-today",
            trace_id: "turn-d",
            day: today,
            epoch: "epoch-2",
            attributes: llm_attributes("chat", 100),
            ..base
        },
    ];
    for s in seeds {
        seed(&pool, s).await;
    }

    let filter = RollupFilter::default();
    let before = purpose_totals(&pool, &filter).await.expect("totals");
    let first = rushdino_agent::tracing::retention::run(&pool, 30, now)
        .await
        .expect("retention");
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
    let second = rushdino_agent::tracing::retention::run(&pool, 30, now)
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

    write_artifact(
        "trace_purpose_rollups.json",
        &json!({
            "now": now.to_rfc3339(),
            "spansDeleted": first.spans_deleted,
            "daysRolledUp": first.days_rolled_up,
            "rollupRows": rollup_rows,
            "totals": after,
        }),
    );
}
