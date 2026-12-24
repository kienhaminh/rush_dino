//! P1-A2 traces for autonomous work and span retention.
//!
//! - Retention rolls seeded old spans into daily aggregates, deletes old
//!   unpinned spans, keeps pinned ones, and a second run changes nothing.
//!
//! Failure modes this guards:
//! - rollup double counts pinned spans or partially deleted days;
//! - NULL agent keys defeat the aggregate primary key.
//!
//! - A delegation is a child span of the delegating turn, with the
//!   delegate's LLM call under it.
//!
//! Writes `trace_delegation.json` and `trace_retention.json` to `$CARGO_TARGET_TMPDIR`.
use crate::support;
use crate::support::{server::write_artifact, signed, signed::serve};

use std::{path::Path, time::Duration};

use axum::{
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use chrono::{Duration as ChronoDuration, Utc};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use sqlx::Row;

const MODEL: &str = "gpt-6.2-astra";
pub(crate) const SECRET: &str = "trace-autonomous-secret";

pub(crate) use crate::support::text_of;

pub(crate) fn sse(delta: Value) -> Response {
    let usage = json!({
        "id": "x", "object": "chat.completion.chunk", "choices": [],
        "usage": {"prompt_tokens": 900, "completion_tokens": 40, "total_tokens": 940},
    });
    format!("data: {delta}\n\ndata: {usage}\n\ndata: [DONE]\n\n").into_response()
}

pub(crate) fn text(content: &str) -> Response {
    sse(json!({
        "id": "x", "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": content}, "finish_reason": "stop"}],
    }))
}

async fn mock_completions(Json(body): Json<Value>) -> Response {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let system = messages.first().map(text_of).unwrap_or_default();
    let last = messages.last().cloned().unwrap_or_default();
    let last_user = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .map(text_of)
        .unwrap_or_default();
    if system.contains("You scout facts for the team.") {
        return text("scouted: three facts");
    }
    if last["role"] == "tool" {
        return text("Message sent.");
    }
    if last_user.contains("message scout please") {
        return tool_call(
            "message_agent",
            json!({"to": "scout", "content": "Find three facts"}),
        );
    }
    text("done")
}

pub(crate) fn tool_call(name: &str, arguments: Value) -> Response {
    sse(json!({
        "id": "x", "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 0, "id": format!("call_{name}"), "type": "function",
            "function": {"name": name, "arguments": arguments.to_string()},
        }]}, "finish_reason": "tool_calls"}],
    }))
}

pub(crate) async fn get(client: &reqwest::Client, url: String) -> Value {
    let response = client
        .get(&url)
        .header(
            "authorization",
            signed::authorization(SECRET, "GET", &signed::path_of(&url), b""),
        )
        .send()
        .await
        .expect("GET");
    assert!(
        response.status().is_success(),
        "GET {url}: {}",
        response.status()
    );
    response.json().await.expect("JSON body")
}

pub(crate) async fn post_json(client: &reqwest::Client, url: String, body: Value) -> Value {
    let bytes = serde_json::to_vec(&body).expect("serialize body");
    let response = client
        .post(&url)
        .header("content-type", "application/json")
        .header(
            "authorization",
            signed::authorization(SECRET, "POST", &signed::path_of(&url), &bytes),
        )
        .body(bytes)
        .send()
        .await
        .expect("POST");
    let status = response.status();
    let body: Value = response.json().await.unwrap_or(Value::Null);
    assert!(status.is_success(), "{url}: {status} {body}");
    body
}

pub(crate) async fn turn(base: &str, message: &str) {
    signed::Signed::new(base.to_owned(), SECRET)
        .turn("desktop", message)
        .await;
}

async fn start_app(home: &Path) -> String {
    start_app_configured(
        home,
        Router::new().merge(crate::support::responses_mock::routes(post(
            mock_completions,
        ))),
        |_| {},
    )
    .await
}

pub(crate) async fn start_app_with(home: &Path, mock: Router) -> String {
    start_app_configured(home, mock, |_| {}).await
}

async fn start_app_configured(
    home: &Path,
    mock: Router,
    configure: impl FnOnce(&mut AppConfig),
) -> String {
    let mock = serve(mock).await;
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("create home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "trace-mock".to_owned(),
        name: "trace-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("{mock}/v1")),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "trace-mock".to_owned(),
        model: "gpt-4o".to_owned(),
    });
    configure(&mut config);
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "trace-mock".to_owned(),
        ProfileSecrets {
            api_key: None,
            access_token: Some("test-key".to_owned()),
            refresh_token: None,
            token_expires_at: None,
        },
    );
    serve(support::build_test_app(home, config, credentials).await).await
}

pub(crate) fn children_of(node: &Value) -> Vec<&Value> {
    node["children"]
        .as_array()
        .map(|items| items.iter().collect())
        .unwrap_or_default()
}

/// These inbox turns produce a reply. The runtime can project a completed status
/// before the trace writer persists the final excerpt and preceding child spans.
pub(crate) async fn settled_inbox_trace(
    client: &reqwest::Client,
    base: &str,
    agent_id: &str,
) -> (Value, Value) {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let list = get(
                client,
                format!("{base}/api/traces?agentId={agent_id}&limit=10"),
            )
            .await;
            let items = list["items"].as_array().cloned().unwrap_or_default();
            if let Some(root) = items.first() {
                if root["status"] != "running" {
                    assert_eq!(items.len(), 1, "one root: {list}");
                    let trace_id = root["traceId"].as_str().expect("traceId");
                    let tree = get(client, format!("{base}/api/traces/{trace_id}")).await;
                    let span = &tree["root"]["span"];
                    if span["status"] != "ok" || !span["outputExcerpt"].is_null() {
                        return (list, tree);
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("inbox trace receives its final output")
}

#[tokio::test]
async fn message_agent_links_main_turn_and_inbox_trace() {
    let home = tempfile::tempdir().expect("temp home");
    let base = start_app(home.path()).await;
    let client = reqwest::Client::new();
    let scout = post_json(
        &client,
        format!("{base}/api/agents"),
        json!({
            "name": "scout",
            "description": "Finds facts",
            "systemPrompt": "You scout facts for the team.",
            "inboxEnabled": true,
            "greet": false
        }),
    )
    .await;

    let scout_id = scout["id"].as_str().expect("created bot UUID").to_owned();
    let main = get(&client, format!("{base}/api/agents/main")).await;
    let main_id = main["id"].as_str().expect("Main UUID");
    turn(&base, "message scout please").await;

    let tree = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let list = get(
                &client,
                format!("{base}/api/traces?conversationId=desktop&limit=10"),
            )
            .await;
            for item in list["items"].as_array().into_iter().flatten() {
                if item["status"] != "running" {
                    let trace_id = item["traceId"].as_str().expect("traceId");
                    let tree = get(&client, format!("{base}/api/traces/{trace_id}")).await;
                    if tree["root"]["span"]["outputExcerpt"] == "Message sent." {
                        return tree;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("turn trace closes");

    let root = &tree["root"];
    assert_eq!(root["span"]["kind"], "request", "{root}");
    assert_eq!(root["span"]["agentId"], main_id, "{root}");
    let children = children_of(root);
    assert!(
        children
            .iter()
            .any(|child| child["span"]["kind"] == "tool_call"
                && child["span"]["name"] == "message_agent"),
        "{root}"
    );

    let (_, scout_tree) = settled_inbox_trace(&client, &base, &scout_id).await;
    let scout_root = &scout_tree["root"];
    assert_eq!(scout_root["span"]["name"], "inbox: scout", "{scout_root}");
    assert_eq!(scout_root["span"]["agentId"], scout_id, "{scout_root}");
    assert_eq!(scout_root["span"]["status"], "ok", "{scout_root}");
    assert_eq!(scout_root["span"]["inputExcerpt"], "Find three facts");
    let scout_calls = children_of(scout_root);
    assert_eq!(scout_calls.len(), 1, "{scout_root}");
    assert_eq!(scout_calls[0]["span"]["kind"], "llm_call");
    assert_eq!(scout_calls[0]["span"]["agentId"], scout_id);
    assert_eq!(
        scout_calls[0]["span"]["outputExcerpt"],
        "scouted: three facts"
    );

    write_artifact(
        "trace_message_agent.json",
        &json!({"mainTrace": tree, "scoutTrace": scout_tree}),
    );
}

struct Seed<'a> {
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

async fn seed(pool: &sqlx::SqlitePool, seed: Seed<'_>) {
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
    let base = Seed {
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
        seed(
            &pool,
            Seed {
                span_id: ["old-llm-1", "old-llm-2", "old-llm-3", "old-llm-4"][i],
                tokens: (1_000, 100, 500),
                cost: 250,
                duration_ms: duration,
                ..base
            },
        )
        .await;
    }
    seed(
        &pool,
        Seed {
            span_id: "old-llm-failed",
            status: "error",
            failure_class: Some("provider_error"),
            duration_ms: 1_000,
            ..base
        },
    )
    .await;
    seed(
        &pool,
        Seed {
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
    seed(
        &pool,
        Seed {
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
    seed(
        &pool,
        Seed {
            span_id: "today-llm",
            day: today,
            tokens: (10, 1, 0),
            duration_ms: 5,
            ..base
        },
    )
    .await;

    let first = rushdino_agent::tracing::retention::run(&pool, 30, now)
        .await
        .expect("retention");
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
    assert_eq!(old_llm["model"], MODEL);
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

    let second = rushdino_agent::tracing::retention::run(&pool, 30, now)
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

    write_artifact(
        "trace_retention.json",
        &json!({
            "now": now.to_rfc3339(),
            "first": {"daysRolledUp": first.days_rolled_up, "spansDeleted": first.spans_deleted},
            "aggregates": after_first,
            "remainingSpans": remaining,
        }),
    );
}
