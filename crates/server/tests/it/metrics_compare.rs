//! Cohort comparison of token usage through `GET /api/metrics/compare`.
//!
//! Against a mock OpenAI-compatible endpoint serving two models:
//! - two turns on `alpha` (one call each) and two on `beta` (a `rushdino memory search`
//!   command through bash, then the answer) return per-turn figures and deltas equal to the mock
//!   usage; `groupBy=model` returns the same figures; after retention rolls the
//!   days up and deletes the spans, the figures are unchanged;
//! - two Epochs of one conversation, the second with an added skill, return a
//!   mean prompt breakdown delta equal to the spans' own, with `skillIndex` and
//!   `l2Slow` grown;
//! - an empty cohort returns zero counts and null rates.
//!
//! Failure modes this guards:
//! - turns counted per call or per purpose instead of per trace;
//! - tool calls missing from a model cohort because tool spans carry no model;
//! - the purpose filter dropping tool calls or letting side calls in;
//! - rolled-up days losing the provider or conversation, or double counting;
//! - an empty cohort dividing by zero or failing the request.
//!
//! Writes `metrics_compare_models.json`, `metrics_compare_epochs.json`, and
//! `metrics_compare_empty.json` to `$CARGO_TARGET_TMPDIR`.
use crate::support;
use crate::support::text_of;
use crate::support::{
    server::{open_db, wait_until, write_artifact},
    signed::{serve, Signed},
};

use std::{path::Path, time::Duration};

use axum::{extract::State, routing::post, Json, Router};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use sqlx::Row;

const ALPHA: &str = "gpt-4.1-mini";
const BETA: &str = "gpt-4.1";

#[derive(Clone, Copy)]
enum Usage {
    PerModel,
    Estimated,
}

/// The engine's estimator (chars / 4 per text) applied to the request as received.
fn estimated_prompt_tokens(body: &Value) -> u64 {
    let tokens = |text: &str| (text.chars().count() as u64 / 4).max(1);
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let mut total = 4 * messages.len() as u64;
    for message in &messages {
        total += tokens(&text_of(message));
    }
    for tool in body["tools"].as_array().into_iter().flatten() {
        let function = &tool["function"];
        total += tokens(&format!(
            "{} {} {}",
            function["name"].as_str().unwrap_or_default(),
            function["description"].as_str().unwrap_or_default(),
            function["parameters"]
        ));
    }
    total
}

async fn mock_completions(State(usage): State<Usage>, Json(body): Json<Value>) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let last = messages.last().cloned().unwrap_or_default();
    let has_tools = body["tools"].as_array().is_some_and(|t| !t.is_empty());
    let model = body["model"].as_str().unwrap_or_default();
    let search = has_tools && model == BETA && last["role"] == "user";
    let delta = if search {
        json!({"choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 0, "id": format!("call_{}", uuid::Uuid::new_v4().simple()), "type": "function",
            "function": {"name": "bash", "arguments": json!({"command": "rushdino memory search release --json"}).to_string()},
        }]}, "finish_reason": "tool_calls"}]})
    } else if has_tools {
        json!({"choices": [{"index": 0, "delta": {"content": "Done."}, "finish_reason": "stop"}]})
    } else {
        json!({"choices": [{"index": 0, "delta": {"content": "{\"triples\": []}"}, "finish_reason": "stop"}]})
    };
    let (prompt, completion, cached) = match (usage, model) {
        (Usage::Estimated, _) => (estimated_prompt_tokens(&body), 10, 0),
        (Usage::PerModel, ALPHA) => (1_200, 30, 400),
        (Usage::PerModel, _) => (2_000, 50, 0),
    };
    let usage = json!({
        "choices": [],
        "usage": {
            "prompt_tokens": prompt, "completion_tokens": completion,
            "total_tokens": prompt + completion,
            "prompt_tokens_details": {"cached_tokens": cached},
        },
    });
    format!("data: {delta}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

fn profile(id: &str, base: &str) -> ProviderProfile {
    ProviderProfile {
        id: id.to_owned(),
        name: id.to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{base}/v1")),
    }
}

async fn start(home: &Path, usage: Usage) -> Signed {
    let mock = serve(
        Router::new()
            .merge(support::responses_mock::routes(post(mock_completions)))
            .with_state(usage),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
    // Exercise static-index accounting for sessions without skill discovery.
    config.capabilities.disabled_tools = vec!["skill_search".into(), "skill_load".into()];
    config.profiles = vec![profile("alpha", &mock), profile("beta", &mock)];
    config.chat_model_choice = Some(support::chat_on("alpha", ALPHA));
    let mut credentials = CredentialsConfig::default();
    for id in ["alpha", "beta"] {
        credentials.profiles.insert(
            id.to_owned(),
            ProfileSecrets {
                api_key: Some("test-key".to_owned()),
                access_token: None,
                refresh_token: None,
                token_expires_at: None,
            },
        );
    }
    let app = support::build_test_app(home, config, credentials).await;
    Signed::new(serve(app).await, "unused")
}

#[derive(Debug)]
struct LlmSpan {
    trace_id: String,
    model: String,
    purpose: String,
    cost: i64,
    breakdown: Value,
}

async fn llm_spans(pool: &sqlx::SqlitePool) -> Vec<LlmSpan> {
    sqlx::query(
        "SELECT trace_id, model, cost_micro_usd, attributes_json FROM trace_spans \
         WHERE kind = 'llm_call' ORDER BY started_at, rowid",
    )
    .fetch_all(pool)
    .await
    .expect("spans")
    .iter()
    .map(|row| {
        let attributes: Value = row
            .get::<Option<String>, _>("attributes_json")
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        LlmSpan {
            trace_id: row.get("trace_id"),
            model: row.get::<Option<String>, _>("model").unwrap_or_default(),
            purpose: attributes["purpose"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            cost: row.get::<Option<i64>, _>("cost_micro_usd").unwrap_or(0),
            breakdown: attributes["promptBreakdown"].clone(),
        }
    })
    .collect()
}

async fn wait_for_turn_calls(pool: &sqlx::SqlitePool, count: usize) -> Vec<LlmSpan> {
    wait_until("turn llm_call spans", || async {
        let spans: Vec<LlmSpan> = llm_spans(pool)
            .await
            .into_iter()
            .filter(|s| s.purpose == "chat" || s.purpose == "tool_loop")
            .collect();
        (spans.len() >= count).then_some(spans)
    })
    .await
}

async fn wait_for_tool_spans(pool: &sqlx::SqlitePool, count: i64) {
    wait_until("tool_call spans", || async {
        let found: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM trace_spans WHERE kind = 'tool_call'")
                .fetch_one(pool)
                .await
                .unwrap();
        (found >= count).then_some(())
    })
    .await;
}

fn assert_close(actual: &Value, expected: f64, what: &str) {
    let actual = actual
        .as_f64()
        .unwrap_or_else(|| panic!("{what} is not a number: {actual}"));
    assert!(
        (actual - expected).abs() < 1e-6,
        "{what}: {actual} != {expected}"
    );
}

fn assert_model_cohorts(response: &Value, cost_per_turn: (f64, f64)) {
    let (a, b, delta) = (
        &response["a"]["figures"],
        &response["b"]["figures"],
        &response["delta"],
    );
    assert_eq!(a["turns"], 2, "{a}");
    assert_eq!(a["calls"], 2, "{a}");
    assert_eq!(a["toolCalls"], 0, "{a}");
    assert_eq!(b["turns"], 2, "{b}");
    assert_eq!(b["calls"], 4, "{b}");
    assert_eq!(b["toolCalls"], 2, "{b}");
    assert_close(&a["tokensPerTurn"]["prompt"], 1_200.0, "a prompt/turn");
    assert_close(&a["tokensPerTurn"]["completion"], 30.0, "a completion/turn");
    assert_close(&a["tokensPerTurn"]["cacheRead"], 400.0, "a cache read/turn");
    assert_close(&b["tokensPerTurn"]["prompt"], 4_000.0, "b prompt/turn");
    assert_close(
        &b["tokensPerTurn"]["completion"],
        100.0,
        "b completion/turn",
    );
    assert_close(&a["cacheHitRate"], 400.0 / 1_200.0, "a cache hit rate");
    assert_close(&b["cacheHitRate"], 0.0, "b cache hit rate");
    assert_close(&a["llmIterationsPerTurn"], 1.0, "a iterations");
    assert_close(&b["llmIterationsPerTurn"], 2.0, "b iterations");
    assert_close(&b["toolCallsPerTurn"], 1.0, "b tool calls/turn");
    assert_close(&a["failureRate"], 0.0, "a failure rate");
    assert!(a["latencyP50Ms"].is_number() && b["latencyP95Ms"].is_number());
    assert_close(&a["costPerTurnMicroUsd"], cost_per_turn.0, "a cost/turn");
    assert_close(&b["costPerTurnMicroUsd"], cost_per_turn.1, "b cost/turn");

    assert_close(
        &delta["tokensPerTurn"]["prompt"],
        2_800.0,
        "delta prompt/turn",
    );
    assert_close(
        &delta["tokensPerTurn"]["completion"],
        70.0,
        "delta completion/turn",
    );
    assert_close(
        &delta["tokensPerTurn"]["cacheRead"],
        -400.0,
        "delta cache read/turn",
    );
    assert_close(
        &delta["tokensPerTurn"]["cacheWrite"],
        0.0,
        "delta cache write/turn",
    );
    assert_close(
        &delta["cacheHitRate"],
        -400.0 / 1_200.0,
        "delta cache hit rate",
    );
    assert_close(&delta["llmIterationsPerTurn"], 1.0, "delta iterations");
    assert_close(&delta["toolCallsPerTurn"], 1.0, "delta tool calls/turn");
    assert_close(
        &delta["costPerTurnMicroUsd"],
        cost_per_turn.1 - cost_per_turn.0,
        "delta cost/turn",
    );
    assert_eq!(delta["turns"], 0);
}

#[tokio::test]
async fn two_models_compare_per_turn_with_exact_deltas() {
    let home = tempfile::tempdir().expect("temp home");
    let api = start(home.path(), Usage::PerModel).await;
    let pool = open_db(home.path()).await;
    for (profile, model, message) in [
        ("alpha", ALPHA, "First alpha question."),
        ("beta", BETA, "First beta question."),
        ("alpha", ALPHA, "Second alpha question."),
        ("beta", BETA, "Second beta question."),
    ] {
        api.turn_with(
            "desktop",
            message,
            json!({"profile_id": profile, "model": model}),
        )
        .await;
    }
    let spans = wait_for_turn_calls(&pool, 6).await;
    wait_for_tool_spans(&pool, 2).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let cost_per_turn = |model: &str| {
        let cost: i64 = spans
            .iter()
            .filter(|s| s.model == model)
            .map(|s| s.cost)
            .sum();
        cost as f64 / 2.0
    };
    let costs = (cost_per_turn(ALPHA), cost_per_turn(BETA));
    assert!(costs.1 > costs.0, "priced models: {costs:?}");

    let query =
        format!("/api/metrics/compare?purpose=chat,tool_loop&a.model={ALPHA}&b.model={BETA}");
    let detailed = api.get(&query).await;
    assert_model_cohorts(&detailed, costs);
    assert!(detailed["rolledUpThrough"].is_null(), "{detailed}");
    let sample = detailed["a"]["figures"]["sampleTraceIds"][0]
        .as_str()
        .expect("sample trace");
    api.get(&format!("/api/traces/{sample}")).await;

    let grouped = api
        .get("/api/metrics/compare?purpose=chat,tool_loop&groupBy=model")
        .await;
    let group = |model: &str| {
        grouped["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|g| g["key"] == model)
            .unwrap_or_else(|| panic!("no group {model}: {grouped}"))["figures"]
            .clone()
    };
    assert_eq!(group(ALPHA), detailed["a"]["figures"]);
    assert_eq!(group(BETA), detailed["b"]["figures"]);

    let later = chrono::Utc::now() + chrono::Duration::days(60);
    let report = rushdino_agent::tracing::retention::run(&pool, 30, later)
        .await
        .expect("retention");
    assert!(report.spans_deleted > 0, "{report:?}");
    let rolled = api.get(&query).await;
    assert!(rolled["rolledUpThrough"].is_string(), "{rolled}");
    assert_model_cohorts(&rolled, costs);
    let by_provider = api
        .get("/api/metrics/compare?purpose=chat,tool_loop&a.provider=openai&a.model=gpt-4.1&b.conversationId=desktop&b.model=gpt-4.1")
        .await;
    assert_eq!(by_provider["a"]["figures"]["calls"], 4, "{by_provider}");
    assert_eq!(by_provider["b"]["figures"]["calls"], 4, "{by_provider}");

    write_artifact(
        "metrics_compare_models.json",
        &json!({"detailed": detailed, "groupedByModel": grouped, "afterRetention": rolled}),
    );
}

fn part(breakdown: &Value, name: &str) -> f64 {
    let value = &breakdown[name];
    value
        .as_f64()
        .or_else(|| value["total"].as_f64())
        .unwrap_or_else(|| panic!("breakdown part {name} missing: {breakdown}"))
}

#[tokio::test]
async fn two_conversations_with_an_added_skill_show_the_breakdown_delta() {
    let home = tempfile::tempdir().expect("temp home");
    let api = start(home.path(), Usage::Estimated).await;
    let pool = open_db(home.path()).await;
    let conv_a = api
        .post(
            "/api/conversations",
            json!({ "title": "Before Skill", "source": "session" }),
        )
        .await;
    let first_conv = conv_a["id"].as_str().expect("first conversation id");
    api.turn(first_conv, "Say hello.").await;
    wait_for_turn_calls(&pool, 1).await;
    api.post(
        "/api/skills",
        json!({
            "name": "compare-probe",
            "description": "Probe skill that grows the live skill index for cohort comparison",
            "instructions": "Probe.",
        }),
    )
    .await;
    let conv_b = api
        .post(
            "/api/conversations",
            json!({ "title": "After Skill", "source": "session" }),
        )
        .await;
    let second_conv = conv_b["id"].as_str().expect("second conversation id");
    assert_ne!(second_conv, first_conv);
    api.turn(second_conv, "Say hello.").await;
    let spans = wait_for_turn_calls(&pool, 2).await;
    let (first, second) = (&spans[0], &spans[1]);
    assert_ne!(first.trace_id, second.trace_id);

    let response = api
        .get(&format!(
            "/api/metrics/compare?purpose=chat&a.conversationId={first_conv}&b.conversationId={second_conv}"
        ))
        .await;
    assert_eq!(response["a"]["figures"]["turns"], 1, "{response}");
    assert_eq!(response["b"]["figures"]["turns"], 1, "{response}");
    let delta = &response["delta"]["meanPromptBreakdown"];
    for name in [
        "skillIndex",
        "l1Static",
        "history",
        "toolDefinitions",
    ] {
        let expected = part(&second.breakdown, name) - part(&first.breakdown, name);
        assert_close(&delta[name], expected, &format!("{name} in {response}"));
    }
    assert!(delta["skillIndex"].as_f64().unwrap() > 0.0, "{response}");
    assert!(delta["l1Static"].as_f64().unwrap() > 0.0, "{response}");

    write_artifact("metrics_compare_conversations.json", &response);
}

#[tokio::test]
async fn an_empty_cohort_returns_zero_counts_and_null_rates() {
    let home = tempfile::tempdir().expect("temp home");
    let api = start(home.path(), Usage::PerModel).await;
    let response = api
        .get("/api/metrics/compare?a.model=no-such-model&b.agentId=no-such-agent&from=2026-01-01&to=2026-01-02")
        .await;
    for side in ["a", "b"] {
        let figures = &response[side]["figures"];
        for count in ["calls", "turns", "toolCalls", "failures", "costMicroUsd"] {
            assert_eq!(figures[count], 0, "{side}.{count}: {figures}");
        }
        for rate in [
            "cacheHitRate",
            "costPerTurnMicroUsd",
            "latencyP50Ms",
            "latencyP95Ms",
            "llmIterationsPerTurn",
            "toolCallsPerTurn",
            "failureRate",
        ] {
            assert!(figures[rate].is_null(), "{side}.{rate}: {figures}");
        }
        assert!(figures["tokensPerTurn"]["prompt"].is_null());
        assert_eq!(figures["meanPromptBreakdown"], json!({}));
    }
    assert!(response["delta"]["tokensPerTurn"]["prompt"].is_null());
    assert!(response["delta"]["cacheHitRate"].is_null());
    assert_eq!(response["a"]["filter"]["from"], "2026-01-01");

    let (status, _) = api
        .call(reqwest::Method::GET, "/api/metrics/compare", None)
        .await;
    assert_eq!(status, reqwest::StatusCode::BAD_REQUEST);
    let (status, _) = api
        .call(
            reqwest::Method::GET,
            "/api/metrics/compare?groupBy=color",
            None,
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::BAD_REQUEST);

    write_artifact("metrics_compare_empty.json", &response);
}

/// A `from` inside a rolled-up day still reads that day's retained spans, so a
/// 24-hour window excludes calls made before it starts.
#[tokio::test]
async fn a_from_inside_a_rolled_up_day_excludes_earlier_calls() {
    let home = tempfile::tempdir().expect("temp home");
    let api = start(home.path(), Usage::PerModel).await;
    let pool = open_db(home.path()).await;
    for message in ["Early alpha question.", "Late alpha question."] {
        api.turn_with("desktop", message, json!({"profile_id": "alpha"}))
            .await;
    }
    let spans = wait_for_turn_calls(&pool, 2).await;
    wait_for_tool_spans(&pool, 0).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let yesterday = (chrono::Utc::now() - chrono::Duration::days(1))
        .date_naive()
        .to_string();
    for (span, hour) in spans.iter().zip(["01", "20"]) {
        sqlx::query(
            "UPDATE trace_spans SET started_at = ?1 || 'T' || ?2 || substr(started_at, 14) \
             WHERE trace_id = ?3",
        )
        .bind(&yesterday)
        .bind(hour)
        .bind(&span.trace_id)
        .execute(&pool)
        .await
        .expect("move trace to yesterday");
    }
    let report = rushdino_agent::tracing::retention::run(&pool, 30, chrono::Utc::now())
        .await
        .expect("retention");
    assert_eq!(report.spans_deleted, 0, "{report:?}");
    assert_eq!(report.days_rolled_up, vec![yesterday.clone()], "{report:?}");

    let compare = api
        .get(&format!(
            "/api/metrics/compare?purpose=chat,tool_loop&from={yesterday}T12:00:00Z&a.model={ALPHA}&b.model={BETA}"
        ))
        .await;
    assert_eq!(compare["rolledUpThrough"], yesterday.as_str(), "{compare}");
    assert_eq!(compare["a"]["figures"]["calls"], 1, "{compare}");
    assert_eq!(compare["a"]["figures"]["turns"], 1, "{compare}");

    let grouped = api
        .get(&format!(
            "/api/metrics/compare?purpose=chat,tool_loop&from={yesterday}T12:00:00Z&groupBy=model"
        ))
        .await;
    assert_eq!(grouped["groups"][0]["figures"]["calls"], 1, "{grouped}");

    let whole_day = api
        .get(&format!(
            "/api/metrics/compare?purpose=chat,tool_loop&from={yesterday}&a.model={ALPHA}&b.model={BETA}"
        ))
        .await;
    assert_eq!(whole_day["a"]["figures"]["calls"], 2, "{whole_day}");
    write_artifact(
        "metrics_compare_partial_day.json",
        &json!({"fromNoon": compare, "groupedFromNoon": grouped, "wholeDay": whole_day}),
    );
}
