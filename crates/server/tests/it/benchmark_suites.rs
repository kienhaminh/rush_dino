//! Benchmark suites over the HTTP API, with two mock models on two profiles
//! and a mock web page:
//! - a three-input suite runs with two models as one Experiment and returns
//!   per-model aggregates over the suite that match the mock usage;
//! - the first run records the page's `web_fetch` response as a suite fixture;
//!   a later run gets the same bytes after the page changed, with no network
//!   request and no summary call;
//! - a drift schedule is created disabled and never fires until the operator
//!   enables it; each firing runs the suite once with the current chat
//!   model, its calls carry the `drift` purpose, and a claimed
//!   firing never runs twice;
//! - two scheduled runs a day apart (the first run's spans moved back one
//!   day) compare in `/api/metrics/compare` by suite version, with manual
//!   runs and other versions left out; the configuration file is unchanged.
//!
//! Writes the runs, fixtures and comparison to
//! `$CARGO_TARGET_TMPDIR/benchmark_suites.json`.
//!
//! Failure modes this guards:
//! - suite aggregates mix models, other runs or inputs of the Experiment;
//! - inputs run out of order, or a run misses an input;
//! - fixtures are not recorded, are overwritten by a later response, or are
//!   not replayed, so a later run sees changed web content;
//! - a schedule fires while disabled, before its interval, or twice for one slot;
//! - scheduled runs use a model other than the chat model, or their
//!   calls land under `chat`/`tool_loop` instead of `drift`;
//! - the suite filter in the comparison includes manual runs or other versions;
//! - a drift run changes the configuration.
use crate::{
    experiment_trials::{profile, secret, send, tool_call, tool_results},
    support,
    trial_results::sse,
};

use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};

use axum::{
    extract::State,
    http::{Method, StatusCode},
    routing::{get, post},
    Json, Router,
};
use chrono::{Duration, NaiveDate, Utc};
use rushdino_common::{AppConfig, CredentialsConfig};
use rushdino_server::suite_schedules::run_due_suite_schedules;
use serde_json::{json, Value};
use support::{
    server::{open_db, wait_until, write_artifact},
    signed::serve,
    text_of,
};

const MODEL_A: &str = "gpt-4.1";
const MODEL_B: &str = "gpt-4.1-mini";
const INPUTS: [&str; 3] = [
    "fetch: read the page",
    "write: first notes",
    "write: second notes",
];

#[derive(Default)]
struct Mock {
    base: Mutex<String>,
    fact: Mutex<u32>,
    page_hits: AtomicUsize,
    summaries: AtomicUsize,
}

type Shared = Arc<Mock>;

/// (prompt, cached, completion) per call of `model`.
fn usage(model: &str) -> (i64, i64, i64) {
    match model {
        MODEL_A => (1000, 400, 100),
        MODEL_B => (2000, 0, 50),
        _ => (300, 0, 20),
    }
}

fn sse_with_usage(calls: Vec<Value>, text: &str, model: &str) -> String {
    let (prompt, cached, completion) = usage(model);
    sse(calls, text, prompt, cached, completion)
}

async fn completions(State(mock): State<Shared>, Json(body): Json<Value>) -> String {
    let model = body["model"].as_str().unwrap_or_default().to_owned();
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let system = messages.first().map(text_of).unwrap_or_default();
    let first_user = messages
        .iter()
        .find(|m| m["role"] == "user" && !support::is_runtime_context(m))
        .map(text_of)
        .unwrap_or_default();
    let after_tools = messages.last().is_some_and(|m| m["role"] == "tool");

    if system.contains("web content extraction") {
        mock.summaries.fetch_add(1, Ordering::SeqCst);
        let all: String = messages.iter().map(text_of).collect();
        let fact = all
            .split("Suite fact: ")
            .nth(1)
            .and_then(|rest| rest.split('<').next())
            .unwrap_or("none")
            .to_owned();
        return sse_with_usage(vec![], &format!("Summary: the fact is {fact}."), "summary");
    }
    if after_tools {
        return sse_with_usage(vec![], &format!("done by {model}"), &model);
    }
    let call = if first_user.starts_with("fetch:") {
        let url = format!("{}/page", mock.base.lock().unwrap());
        tool_call("web_fetch", json!({"url": url}))
    } else {
        tool_call("write", json!({"path": "notes.md", "content": first_user}))
    };
    sse_with_usage(vec![call], "", &model)
}

async fn page(State(mock): State<Shared>) -> ([(&'static str, &'static str); 1], String) {
    mock.page_hits.fetch_add(1, Ordering::SeqCst);
    let fact = *mock.fact.lock().unwrap();
    (
        [("content-type", "text/html")],
        format!("<html><body><main><p>Suite fact: {fact}</p></main></body></html>"),
    )
}

async fn finished_run(app: &Router, run: &str) -> Value {
    let uri = format!("/api/suite-runs/{run}");
    wait_until("suite run to finish", || async {
        let (status, results) = send(app, Method::GET, &uri, Value::Null).await;
        (status == StatusCode::OK && results["finished"] == true).then_some(results)
    })
    .await
}

fn model_results<'a>(results: &'a Value, model: &str) -> &'a Value {
    results["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["model"] == model)
        .expect("model results")
}

fn conversations(results: &Value) -> Vec<String> {
    results["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|input| input["models"].as_array().unwrap().iter())
        .flat_map(|model| model["trials"].as_array().unwrap().iter())
        .map(|trial| trial["conversationId"].as_str().unwrap().to_owned())
        .collect()
}

/// `(summary calls, purposes of the other LLM calls)` over `conversations`.
async fn llm_purposes(pool: &sqlx::SqlitePool, conversations: &[String]) -> (usize, Vec<String>) {
    let mut summaries = 0;
    let mut purposes = Vec::new();
    for conversation in conversations {
        let rows: Vec<String> = sqlx::query_scalar(
            "SELECT json_extract(attributes_json, '$.purpose') FROM trace_spans WHERE kind = 'llm_call' AND conversation_id = ?",
        )
        .bind(conversation)
        .fetch_all(pool)
        .await
        .expect("llm spans");
        for purpose in rows {
            if purpose == "web_fetch" {
                summaries += 1;
            } else {
                purposes.push(purpose);
            }
        }
    }
    purposes.sort();
    purposes.dedup();
    (summaries, purposes)
}

/// A model's aggregate over the three inputs, one Trial each, plus `summaries`
/// `web_fetch` summary calls.
fn assert_suite_figures(entry: &Value, model: &str, summaries: i64) {
    let (prompt, cached, completion) = usage(model);
    let (s_prompt, _, s_completion) = usage("summary");
    assert_eq!(entry["model"], model, "{entry}");
    assert_eq!(entry["trials"], 3, "{entry}");
    assert_eq!(entry["statusCounts"], json!({"completed": 3}), "{entry}");
    let figures = &entry["figures"];
    assert_eq!(figures["turns"], 3, "{entry}");
    assert_eq!(figures["calls"], 6 + summaries, "{entry}");
    assert_eq!(figures["toolCalls"], 3, "{entry}");
    assert_eq!(figures["failures"], 0, "{entry}");
    assert_eq!(
        figures["tokens"]["prompt"],
        6 * prompt + summaries * s_prompt,
        "{entry}"
    );
    assert_eq!(figures["tokens"]["cacheRead"], 6 * cached, "{entry}");
    assert_eq!(
        figures["tokens"]["completion"],
        6 * completion + summaries * s_completion,
        "{entry}"
    );
    assert_eq!(entry["perTrial"]["llmCalls"]["n"], 3, "{entry}");
    assert_eq!(entry["perTrial"]["toolCalls"]["mean"], 1.0, "{entry}");
}

fn assert_inputs_in_order(results: &Value, models: usize) {
    let inputs = results["inputs"].as_array().unwrap();
    assert_eq!(inputs.len(), 3, "{results}");
    for (position, input) in inputs.iter().enumerate() {
        assert_eq!(input["position"], position, "{input}");
        assert_eq!(input["input"]["input"], INPUTS[position], "{input}");
        assert_eq!(input["models"].as_array().unwrap().len(), models, "{input}");
    }
    assert_eq!(
        results["run"]["inputIds"],
        json!(inputs
            .iter()
            .map(|i| i["input"]["id"].clone())
            .collect::<Vec<_>>())
    );
}

/// The `web_fetch` results the run's fetch input got.
async fn fetch_results(pool: &sqlx::SqlitePool, results: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for model in results["inputs"][0]["models"].as_array().unwrap() {
        for trial in model["trials"].as_array().unwrap() {
            out.extend(tool_results(pool, trial["conversationId"].as_str().unwrap()).await);
        }
    }
    out
}

async fn run_suite(app: &Router, experiment: &str, body: Value) -> Value {
    let (status, queued) = send(
        app,
        Method::POST,
        &format!("/api/experiments/{experiment}/suite-runs"),
        body,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{queued}");
    finished_run(app, queued["run"]["id"].as_str().unwrap()).await
}

/// Moves the spans of `conversations` back one day; returns their new day.
async fn shift_back_one_day(pool: &sqlx::SqlitePool, conversations: &[String]) -> NaiveDate {
    let mut days = std::collections::BTreeSet::new();
    for conversation in conversations {
        let spans: Vec<(String, String)> =
            sqlx::query_as("SELECT span_id, started_at FROM trace_spans WHERE conversation_id = ?")
                .bind(conversation)
                .fetch_all(pool)
                .await
                .expect("spans to shift");
        for (span, started_at) in spans {
            let shifted = chrono::DateTime::parse_from_rfc3339(&started_at).expect("span time")
                - Duration::days(1);
            days.insert(shifted.date_naive());
            sqlx::query("UPDATE trace_spans SET started_at = ? WHERE span_id = ?")
                .bind(shifted.to_rfc3339())
                .bind(span)
                .execute(pool)
                .await
                .expect("shift span");
        }
    }
    assert_eq!(days.len(), 1, "a run straddled midnight: {days:?}");
    days.into_iter().next().unwrap()
}

async fn span_day(pool: &sqlx::SqlitePool, conversation: &str) -> NaiveDate {
    let started_at: String =
        sqlx::query_scalar("SELECT MIN(started_at) FROM trace_spans WHERE conversation_id = ?")
            .bind(conversation)
            .fetch_one(pool)
            .await
            .expect("span day");
    chrono::DateTime::parse_from_rfc3339(&started_at)
        .expect("span time")
        .date_naive()
}

async fn compare(app: &Router, query: &str) -> Value {
    let (status, body) = send(
        app,
        Method::GET,
        &format!("/api/metrics/compare?{query}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{query}: {body}");
    body
}

#[tokio::test]
async fn suites_run_with_models_and_drift_on_schedule() {
    let home = tempfile::tempdir().expect("temp home");
    let mock: Shared = Arc::default();
    *mock.fact.lock().unwrap() = 42;
    let base = serve(
        Router::new()
            .route("/v1/chat/completions", post(completions))
            .route("/page", get(page))
            .with_state(mock.clone()),
    )
    .await;
    *mock.base.lock().unwrap() = base.replace("127.0.0.1", "localhost");

    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("init home");
    let config_path = home.path().join("config.toml");
    let mut config = AppConfig::load_from_path(&config_path).expect("default config");
    config.profiles = vec![profile("mock-a", &base), profile("mock-b", &base)];
    config.chat_model_choice = Some(crate::support::chat_on("mock-a", MODEL_A));
    config.knowledge_graph.enabled = false;
    let mut credentials = CredentialsConfig::default();
    for id in ["mock-a", "mock-b"] {
        credentials.profiles.insert(id.to_owned(), secret());
    }
    let (app, state) = support::build_test_app_with_state(home.path(), config, credentials).await;
    let pool = open_db(home.path()).await;
    let mut artifact = serde_json::Map::new();

    let (status, suite) = send(
        &app,
        Method::POST,
        "/api/suites",
        json!({
            "name": "Daily bench",
            "inputs": INPUTS.iter().map(|input| json!({"input": input})).collect::<Vec<_>>(),
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{suite}");
    assert_eq!(suite["latestVersion"], 1, "{suite}");
    let suite_id = suite["id"].as_str().unwrap().to_owned();

    // A three-input suite with two models.
    let exp = crate::experiment_trials::create_experiment(
        &app,
        "Suite vs two models",
        &["mock-a", "mock-b"],
    )
    .await;
    let first = run_suite(&app, &exp, json!({"suiteId": suite_id, "repeats": 1})).await;
    assert_eq!(first["run"]["version"], 1);
    assert!(first["run"]["scheduleId"].is_null());
    assert_inputs_in_order(&first, 2);
    let models = first["models"].as_array().unwrap();
    assert_eq!(models.len(), 2, "{first}");
    assert_eq!(models[0]["model"], MODEL_A, "{first}");
    let mut summaries = 0;
    for model in [MODEL_A, MODEL_B] {
        let entry = model_results(&first, model);
        let own: Vec<String> = first["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|i| i["models"].as_array().unwrap().iter())
            .filter(|m| m["model"] == model)
            .flat_map(|m| m["trials"].as_array().unwrap().iter())
            .map(|t| t["conversationId"].as_str().unwrap().to_owned())
            .collect();
        let (model_summaries, purposes) = llm_purposes(&pool, &own).await;
        assert_eq!(purposes, vec!["chat", "tool_loop"], "{model}");
        assert_suite_figures(entry, model, model_summaries as i64);
        summaries += model_summaries;
    }
    assert_eq!(summaries, 1, "one Trial fetched, the other got the cache");
    let changed = &first["inputs"][0]["models"][0]["trials"][0];
    let original_epoch = changed["epochId"].as_str().unwrap();
    sqlx::query("INSERT INTO prompt_epochs (id,digest,layers_json,agents_json,tool_digest,created_at) SELECT 'later-suite-epoch','later-suite-digest',layers_json,agents_json,tool_digest,created_at FROM prompt_epochs WHERE id = ?")
        .bind(original_epoch).execute(&pool).await.unwrap();
    sqlx::query("UPDATE trials SET epoch_id='later-suite-epoch', status='failed' WHERE id=?")
        .bind(changed["id"].as_str().unwrap())
        .execute(&pool)
        .await
        .unwrap();
    let (_, mixed) = send(
        &app,
        Method::GET,
        &format!("/api/suite-runs/{}", first["run"]["id"].as_str().unwrap()),
        Value::Null,
    )
    .await;
    assert_eq!(mixed["mixedEpochs"], true, "{mixed}");
    assert_eq!(mixed["inputs"][0]["mixedEpochs"], true, "{mixed}");
    assert_eq!(mixed["inputs"][0]["models"][0]["mixedEpochs"], false);
    let entry = model_results(&mixed, MODEL_A);
    assert_eq!(entry["mixedEpochs"], true, "{entry}");
    let later = entry["epochCohorts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["epochId"] == "later-suite-epoch")
        .unwrap();
    assert_eq!(later["trials"], 1, "{later}");
    assert_eq!(later["statusCounts"], json!({"failed": 1}), "{later}");
    assert_eq!(
        later["figures"]["costMicroUsd"], changed["figures"]["costMicroUsd"],
        "{later}"
    );
    assert!(later["spread"].as_object().unwrap().is_empty(), "{later}");
    assert_eq!(
        mixed["inputs"][0]["models"][0]["epochCohorts"][0]["epochId"],
        "later-suite-epoch"
    );
    sqlx::query("UPDATE trials SET epoch_id=?, status='completed' WHERE id=?")
        .bind(original_epoch)
        .bind(changed["id"].as_str().unwrap())
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(mock.page_hits.load(Ordering::SeqCst), 1);
    let recorded = fetch_results(&pool, &first).await;
    assert_eq!(recorded.len(), 2, "{recorded:?}");
    assert_eq!(recorded[0], recorded[1]);
    assert!(recorded[0].contains("42"), "{}", recorded[0]);

    let (status, fixtures) = send(
        &app,
        Method::GET,
        &format!("/api/suites/{suite_id}/versions/1/fixtures"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{fixtures}");
    let items = fixtures["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{fixtures}");
    assert_eq!(items[0]["position"], 0);
    assert_eq!(items[0]["tool"], "web_fetch");
    assert_eq!(items[0]["response"], recorded[0].as_str());
    artifact.insert("manualRun".into(), first.clone());
    artifact.insert("fixtures".into(), fixtures.clone());

    // The skills list reports a skill's suite and how its latest run ended.
    let (status, _) = send(
        &app,
        Method::POST,
        "/api/skills",
        json!({"name": "standup", "description": "Summarise yesterday.", "instructions": "# Standup"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    sqlx::query("UPDATE benchmark_suites SET skill = 'standup' WHERE id = ?")
        .bind(&suite_id)
        .execute(&pool)
        .await
        .unwrap();
    let standup_evals = || async {
        let (_, skills) = send(&app, Method::GET, "/api/skills", Value::Null).await;
        skills["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|skill| skill["name"] == "standup")
            .unwrap()["evals"]
            .clone()
    };
    let evals = standup_evals().await;
    assert_eq!(evals["inputs"], INPUTS.len(), "{evals}");
    assert_eq!(evals["lastRun"]["status"], "passed", "{evals}");
    assert_eq!(evals["lastRun"]["experimentId"], exp.as_str(), "{evals}");
    sqlx::query(
        "UPDATE trials SET status = 'failed' WHERE id = (
           SELECT t.id FROM trials t JOIN suite_run_inputs i ON i.input_id = t.input_id
           WHERE i.run_id = ? LIMIT 1)",
    )
    .bind(first["run"]["id"].as_str().unwrap())
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(standup_evals().await["lastRun"]["status"], "failed");
    sqlx::query("UPDATE benchmark_suites SET skill = NULL WHERE id = ?")
        .bind(&suite_id)
        .execute(&pool)
        .await
        .unwrap();

    // The page changes; a later run replays the recorded response.
    *mock.fact.lock().unwrap() = 43;
    let summaries_before = mock.summaries.load(Ordering::SeqCst);
    let second = run_suite(&app, &exp, json!({"suiteId": suite_id, "repeats": 1})).await;
    assert_ne!(second["run"]["id"], first["run"]["id"]);
    assert_eq!(
        mock.page_hits.load(Ordering::SeqCst),
        1,
        "a replay hit the network"
    );
    assert_eq!(mock.summaries.load(Ordering::SeqCst), summaries_before);
    for replayed in fetch_results(&pool, &second).await {
        assert_eq!(replayed, recorded[0], "a later run saw changed web content");
    }
    assert_suite_figures(model_results(&second, MODEL_A), MODEL_A, 0);
    assert_suite_figures(model_results(&second, MODEL_B), MODEL_B, 0);
    let (_, fixtures_after) = send(
        &app,
        Method::GET,
        &format!("/api/suites/{suite_id}/versions/1/fixtures"),
        Value::Null,
    )
    .await;
    assert_eq!(fixtures_after, fixtures, "a replay changed the fixtures");
    artifact.insert("replayRun".into(), second.clone());

    // A drift schedule: disabled until the operator enables it.
    let config_before = std::fs::read(&config_path).expect("config bytes");
    let (status, schedule) = send(
        &app,
        Method::POST,
        &format!("/api/suites/{suite_id}/schedules"),
        json!({"intervalHours": 24, "repeats": 1}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{schedule}");
    assert_eq!(schedule["enabled"], false);
    assert!(schedule["nextRunAt"].is_null());
    let schedule_id = schedule["id"].as_str().unwrap().to_owned();
    let now = Utc::now();
    let fired = run_due_suite_schedules(&state, now + Duration::hours(48))
        .await
        .expect("tick");
    assert!(fired.is_empty(), "a disabled schedule fired");

    let (status, enabled) = send(
        &app,
        Method::PUT,
        &format!("/api/suite-schedules/{schedule_id}"),
        json!({"enabled": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{enabled}");
    assert_eq!(enabled["enabled"], true);
    let next: chrono::DateTime<Utc> = enabled["nextRunAt"].as_str().unwrap().parse().unwrap();
    assert!(next >= now + Duration::hours(24), "{enabled}");
    let fired = run_due_suite_schedules(&state, now + Duration::hours(1))
        .await
        .expect("tick");
    assert!(fired.is_empty(), "the schedule fired before its interval");

    let day_one = next + Duration::minutes(1);
    let fired = run_due_suite_schedules(&state, day_one)
        .await
        .expect("tick");
    assert_eq!(fired.len(), 1);
    assert_eq!(fired[0].schedule_id.as_deref(), Some(schedule_id.as_str()));
    assert!(run_due_suite_schedules(&state, day_one)
        .await
        .expect("tick")
        .is_empty());
    let drift_one = finished_run(&app, &fired[0].id).await;
    assert_inputs_in_order(&drift_one, 1);
    let current = &drift_one["models"][0];
    assert_eq!(current["profileId"], "mock-a", "{current}");
    assert_suite_figures(current, MODEL_A, 0);
    let one = conversations(&drift_one);
    assert_eq!(
        llm_purposes(&pool, &one).await,
        (0, vec!["drift".to_owned()])
    );
    let day_a = shift_back_one_day(&pool, &one).await;

    let fired = run_due_suite_schedules(&state, day_one + Duration::hours(24))
        .await
        .expect("tick");
    assert_eq!(fired.len(), 1);
    let drift_two = finished_run(&app, &fired[0].id).await;
    assert_eq!(
        drift_two["run"]["experimentId"],
        drift_one["run"]["experimentId"]
    );
    assert_eq!(
        drift_two["models"][0]["model"], current["model"],
        "the unchanged configuration resolved to another model"
    );
    let two = conversations(&drift_two);
    assert_eq!(
        llm_purposes(&pool, &two).await,
        (0, vec!["drift".to_owned()])
    );
    let day_b = span_day(&pool, &two[0]).await;
    assert_eq!(day_b - day_a, Duration::days(1));
    assert_eq!(mock.page_hits.load(Ordering::SeqCst), 1);
    artifact.insert("driftRuns".into(), json!([drift_one, drift_two]));

    // The two scheduled runs, compared by suite version.
    let window = |day: NaiveDate| format!("from={day}&to={}", day + Duration::days(1));
    let query = format!(
        "suiteId={suite_id}&suiteVersion=1&purpose=drift&a.{}&b.{}",
        window(day_a).replace('&', "&a."),
        window(day_b).replace('&', "&b."),
    );
    let compared = compare(&app, &query).await;
    let (prompt, cached, completion) = usage(MODEL_A);
    for side in ["a", "b"] {
        let cohort = &compared[side];
        assert_eq!(cohort["filter"]["suiteId"], suite_id.as_str(), "{cohort}");
        assert_eq!(cohort["filter"]["suiteVersion"], 1, "{cohort}");
        let figures = &cohort["figures"];
        assert_eq!(figures["turns"], 3, "{side}: {figures}");
        assert_eq!(figures["calls"], 6, "{side}: {figures}");
        assert_eq!(figures["toolCalls"], 3, "{side}: {figures}");
        assert_eq!(figures["tokens"]["prompt"], 6 * prompt, "{side}: {figures}");
        assert_eq!(
            figures["tokens"]["cacheRead"],
            6 * cached,
            "{side}: {figures}"
        );
        assert_eq!(
            figures["tokens"]["completion"],
            6 * completion,
            "{side}: {figures}"
        );
        assert_eq!(figures["failures"], 0, "{side}: {figures}");
    }
    let delta = &compared["delta"];
    assert_eq!(delta["calls"], 0, "{delta}");
    assert_eq!(delta["tokensPerTurn"]["prompt"], 0.0, "{delta}");
    assert_eq!(delta["costPerTurnMicroUsd"], 0.0, "{delta}");
    assert_eq!(delta["failureRate"], 0.0, "{delta}");
    artifact.insert("compare".into(), compared.clone());

    let by_purpose = compare(&app, &format!("suiteId={suite_id}&groupBy=purpose")).await;
    let keys: Vec<&str> = by_purpose["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["key"].as_str().unwrap())
        .collect();
    assert_eq!(
        keys,
        vec!["drift"],
        "manual runs leaked into the suite filter"
    );
    let by_day = compare(
        &app,
        &format!("suiteId={suite_id}&suiteVersion=1&purpose=drift&groupBy=day"),
    )
    .await;
    let days: Vec<&str> = by_day["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["key"].as_str().unwrap())
        .collect();
    assert_eq!(days, vec![day_a.to_string(), day_b.to_string()]);
    let other_version = compare(
        &app,
        &format!("suiteId={suite_id}&suiteVersion=2&a.purpose=drift&b.purpose=drift"),
    )
    .await;
    assert_eq!(other_version["a"]["figures"]["calls"], 0, "{other_version}");
    let (status, _) = send(
        &app,
        Method::GET,
        "/api/metrics/compare?suiteVersion=1&groupBy=day",
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    artifact.insert("byDay".into(), by_day);

    assert_eq!(
        std::fs::read(&config_path).expect("config bytes"),
        config_before,
        "a drift run changed the configuration"
    );
    write_artifact("benchmark_suites.json", &Value::Object(artifact));
}
