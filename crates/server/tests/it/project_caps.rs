//! Per-Project USD caps; calls that are not API-key calls to priced models
//! are recorded and never capped.
//!
//! `two_projects_*`: two Plans run at once, each linked to its own Project.
//! Project A has a 0.5 USD override; Project B falls back to
//! `daily_usd_per_project`. A's first node crosses A's cap, so only Plan A
//! pauses with `budget_exhausted` while Plan B completes. `/api/limits/today`
//! attributes each Plan's node spend to its Project. Clearing A's override
//! lets A resume and finish. Writes `$CARGO_TARGET_TMPDIR/project_caps.json`.
//!
//! `oauth_calls_*`: an Anthropic OAuth mock serving an unpriced model, then a
//! priced one, runs under a zero global USD cap. Both cron turns of each run
//! reach the provider, the ledger counts their tokens and no USD, and the
//! cap reads as exceeded without stopping them. Writes
//! `$CARGO_TARGET_TMPDIR/oauth_uncapped.json`.
//!
//! Failure modes this guards:
//! - a Project's cap pauses Plans of other Projects, or the global scope;
//! - Plan node spend is not attributed to the Plan's Project;
//! - the per-Project default is ignored when a Project has no override;
//! - clearing an override keeps the old cap;
//! - OAuth or unpriced calls are denied or warned by a USD cap;
//! - an OAuth call to a priced model is charged USD;
//! - OAuth or unpriced calls are not recorded in the ledger.
use crate::support;

use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{extract::State, http::HeaderMap, response::IntoResponse, routing::post, Json, Router};
use rushdino_common::{
    config::{AuthMethod, LimitsConfig, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use support::{
    signed::{serve, Signed},
    two_part_plan::{plan_graph, text_of, verification},
};

const SECRET: &str = "project-caps-operator-secret";
const PRICED_MODEL: &str = "gpt-6-astra";
const INPUT_USD_PER_TOKEN: f64 = 10.0 / 1_000_000.0;
const OUTPUT_USD_PER_TOKEN: f64 = 50.0 / 1_000_000.0;
const UNPRICED_MODEL: &str = "claude-mock-unpriced";
const PRICED_OAUTH_MODEL: &str = "claude-sonnet-4-6";

type Log = Arc<Mutex<Vec<(String, u32, u32)>>>;

fn usd(prompt: u32, completion: u32) -> f64 {
    f64::from(prompt) * INPUT_USD_PER_TOKEN + f64::from(completion) * OUTPUT_USD_PER_TOKEN
}

fn cost_of(log: &Log, labels: &[&str]) -> f64 {
    log.lock()
        .unwrap()
        .iter()
        .filter(|(label, _, _)| labels.is_empty() || labels.contains(&label.as_str()))
        .map(|(_, prompt, completion)| usd(*prompt, *completion))
        .sum()
}

fn close(actual: &Value, expected: f64, context: &Value) {
    let actual = actual.as_f64().unwrap_or(f64::NAN);
    assert!(
        (actual - expected).abs() < 1e-6,
        "{actual} != {expected}: {context}"
    );
}

async fn mock_openai(State(log): State<Log>, Json(body): Json<Value>) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let system = messages.first().map(text_of).unwrap_or_default();
    let last = messages.last().cloned().unwrap_or_default();
    let last_user = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .map(text_of)
        .unwrap_or_default();

    let (label, delta, prompt, completion) = if system.contains("isolated plan node") {
        let (label, text, prompt, completion) =
            if last_user.contains("Evaluate every success criterion") {
                ("verify", verification(&last_user), 1_000, 100)
            } else if last_user.contains("Write part A.") {
                ("node-a", "Part A: the opening.".to_owned(), 20_000, 10_000)
            } else {
                ("node-b", "Part B: the closing.".to_owned(), 1_000, 100)
            };
        (label, json!({"content": text}), prompt, completion)
    } else if last["role"] != "tool" && last_user.contains("draft plan") {
        let arguments = json!({"action": "create", "graph": plan_graph()});
        (
            "chat",
            json!({"tool_calls": [{
                "index": 0, "id": format!("call_{}", uuid::Uuid::new_v4().simple()), "type": "function",
                "function": {"name": "plan", "arguments": arguments.to_string()},
            }]}),
            1_000,
            100,
        )
    } else {
        ("chat", json!({"content": "Plan drafted."}), 1_000, 100)
    };
    log.lock()
        .unwrap()
        .push((label.to_owned(), prompt, completion));
    let finish = if delta.get("tool_calls").is_some() {
        "tool_calls"
    } else {
        "stop"
    };
    let chunk = json!({
        "id": "x", "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": delta, "finish_reason": finish}],
    });
    let usage = json!({
        "id": "x", "object": "chat.completion.chunk", "choices": [],
        "usage": {"prompt_tokens": prompt, "completion_tokens": completion, "total_tokens": prompt + completion},
    });
    format!("data: {chunk}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

fn cap_for<'a>(limits: &'a Value, project: &str) -> &'a Value {
    limits["caps"]
        .as_array()
        .expect("caps")
        .iter()
        .find(|cap| cap["projectId"] == project)
        .unwrap_or_else(|| panic!("no cap entry for {project}: {limits}"))
}

async fn draft_plan(api: &Signed, known: &[String]) -> String {
    api.turn("desktop", "draft plan").await;
    api.get("/api/plans").await["items"]
        .as_array()
        .expect("plans")
        .iter()
        .filter_map(|plan| plan["planId"].as_str())
        .find(|id| !known.iter().any(|known| known == id))
        .expect("a new plan")
        .to_owned()
}

async fn start(api: &Signed, plan: &str, command: &str) {
    let detail = api.get(&format!("/api/plans/{plan}")).await;
    api.send(
        reqwest::Method::POST,
        &format!("/api/plans/{plan}/commands"),
        json!({"action": "start", "commandId": command, "expectedVersion": detail["planVersion"]}),
    )
    .await;
}

async fn run_projects(home: &Path) -> Value {
    let log: Log = Arc::default();
    let mock = serve(
        Router::new()
            .route("/v1/chat/completions", post(mock_openai))
            .with_state(log.clone()),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("create home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "caps-mock".to_owned(),
        name: "caps-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        default_model: PRICED_MODEL.to_owned(),
        base_url: Some(format!("{mock}/v1")),
    }];
    config.background_model = Some(rushdino_common::config::BackgroundModel::new(
        "caps-mock".to_owned(),
        PRICED_MODEL.to_owned(),
    ));
    config.security.hmac_auth_enabled = true;
    config.limits = LimitsConfig {
        daily_usd_per_project: Some(100.0),
        ..Default::default()
    };
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "caps-mock".to_owned(),
        ProfileSecrets {
            api_key: Some("test-key".to_owned()),
            ..Default::default()
        },
    );
    let api = Signed::new(
        serve(support::build_test_app(home, config, credentials).await).await,
        SECRET,
    );

    let alpha = api
        .send(
            reqwest::Method::POST,
            "/api/projects",
            json!({"name": "Alpha", "dailyUsdCap": 0.5}),
        )
        .await;
    assert_eq!(alpha["dailyUsdCap"], 0.5, "{alpha}");
    let beta = api
        .send(
            reqwest::Method::POST,
            "/api/projects",
            json!({"name": "Beta"}),
        )
        .await;
    assert_eq!(beta["dailyUsdCap"], Value::Null, "{beta}");
    let alpha = alpha["id"].as_str().expect("alpha id").to_owned();
    let beta = beta["id"].as_str().expect("beta id").to_owned();

    let plan_a = draft_plan(&api, &[]).await;
    let plan_b = draft_plan(&api, std::slice::from_ref(&plan_a)).await;
    for (project, plan) in [(&alpha, &plan_a), (&beta, &plan_b)] {
        api.send(
            reqwest::Method::POST,
            &format!("/api/projects/{project}/plans"),
            json!({"planId": plan}),
        )
        .await;
    }

    start(&api, &plan_a, "caps-start-a").await;
    start(&api, &plan_b, "caps-start-b").await;
    let completed_b = api.wait_for_plan(&plan_b, "completed").await;
    let paused_a = api.wait_for_plan(&plan_a, "waiting_for_input").await;
    assert_eq!(paused_a["reason"], "budget_exhausted", "{paused_a}");
    let attempts = paused_a["attempts"].as_array().expect("attempts");
    assert_eq!(
        attempts.len(),
        1,
        "node b of plan A must not start: {paused_a}"
    );
    assert_eq!(completed_b["reason"], "criteria_verified", "{completed_b}");

    let at_cap = api.get("/api/limits/today").await;
    let global = &at_cap["caps"][0];
    assert_eq!(global["scope"], "global", "{at_cap}");
    assert_eq!(global["capUsd"], Value::Null, "{at_cap}");
    assert_eq!(global["exceeded"], false, "{at_cap}");
    close(&at_cap["spentUsd"], cost_of(&log, &[]), &at_cap);
    close(&at_cap["heldUsd"], 0.0, &at_cap);

    let cap_a = cap_for(&at_cap, &alpha);
    assert_eq!(cap_a["scope"], "project", "{at_cap}");
    assert_eq!(cap_a["capUsd"], 0.5, "{at_cap}");
    assert_eq!(cap_a["override"]["dailyUsdCap"], 0.5, "{at_cap}");
    assert_eq!(cap_a["exceeded"], true, "{at_cap}");
    assert_eq!(cap_a["usdExceeded"], true, "{at_cap}");
    close(&cap_a["usedUsd"], usd(20_000, 10_000), &at_cap);

    let cap_b = cap_for(&at_cap, &beta);
    assert_eq!(cap_b["capUsd"], 100.0, "{at_cap}");
    assert_eq!(cap_b["override"]["dailyUsdCap"], Value::Null, "{at_cap}");
    assert_eq!(cap_b["exceeded"], false, "{at_cap}");
    close(
        &cap_b["usedUsd"],
        usd(20_000, 10_000) + usd(1_000, 100) + usd(1_000, 100),
        &at_cap,
    );

    let cleared = api
        .send(
            reqwest::Method::PATCH,
            &format!("/api/projects/{alpha}"),
            json!({"dailyUsdCap": null}),
        )
        .await;
    assert_eq!(cleared["dailyUsdCap"], Value::Null, "{cleared}");
    assert_eq!(cleared["name"], "Alpha", "{cleared}");
    let resume = api
        .send(
            reqwest::Method::POST,
            &format!("/api/plans/{plan_a}/commands"),
            json!({"action": "resume", "commandId": "caps-resume-a", "expectedVersion": paused_a["planVersion"]}),
        )
        .await;
    assert_eq!(resume["state"], "executing", "{resume}");
    let completed_a = api.wait_for_plan(&plan_a, "completed").await;

    let after = api.get("/api/limits/today").await;
    let cap_a_after = cap_for(&after, &alpha);
    assert_eq!(cap_a_after["capUsd"], 100.0, "{after}");
    assert_eq!(cap_a_after["exceeded"], false, "{after}");
    close(
        &cap_a_after["usedUsd"],
        cap_b["usedUsd"].as_f64().unwrap(),
        &after,
    );
    close(&after["spentUsd"], cost_of(&log, &[]), &after);

    let served = log.lock().unwrap().clone();
    json!({
        "projects": {"alpha": alpha, "beta": beta},
        "plans": {"alpha": plan_a, "beta": plan_b},
        "planAAtCap": {"state": paused_a["state"], "reason": paused_a["reason"]},
        "planBWhileACapped": {"state": completed_b["state"], "reason": completed_b["reason"]},
        "limitsAtCap": at_cap,
        "planAAfterOverrideCleared": {"state": completed_a["state"], "reason": completed_a["reason"]},
        "limitsAfter": after,
        "servedCalls": served.iter().map(|(label, prompt, completion)| json!({"label": label, "promptTokens": prompt, "completionTokens": completion})).collect::<Vec<_>>(),
    })
}

#[tokio::test]
async fn two_projects_only_the_capped_projects_plan_pauses() {
    let home = tempfile::tempdir().expect("temp home");
    let artifact = run_projects(home.path()).await;
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("project_caps.json");
    std::fs::write(&path, serde_json::to_string_pretty(&artifact).unwrap())
        .expect("write artifact");
}

const OAUTH_PROMPT: u32 = 6_000;
const OAUTH_COMPLETION: u32 = 100;

async fn mock_anthropic(
    State(log): State<Log>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> axum::response::Response {
    let bearer = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    log.lock()
        .unwrap()
        .push((bearer, OAUTH_PROMPT, OAUTH_COMPLETION));
    if body["stream"].as_bool().unwrap_or(false) {
        let events = [
            json!({"type": "message_start", "message": {"usage": {"input_tokens": OAUTH_PROMPT, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0}}}),
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "cron done"}}),
            json!({"type": "content_block_stop", "index": 0}),
            json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": OAUTH_COMPLETION}}),
            json!({"type": "message_stop"}),
        ];
        let sse: String = events
            .iter()
            .map(|event| format!("data: {event}\n\n"))
            .collect();
        (
            [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
            sse,
        )
            .into_response()
    } else {
        Json(json!({
            "id": "msg_cron", "type": "message", "role": "assistant",
            "content": [{"type": "text", "text": "cron done"}],
            "model": body["model"], "stop_reason": "end_turn",
            "usage": {"input_tokens": OAUTH_PROMPT, "output_tokens": OAUTH_COMPLETION},
        }))
        .into_response()
    }
}

async fn run_cron(api: &Signed, cron: &str) -> Value {
    api.send(
        reqwest::Method::POST,
        &format!("/api/cron/{cron}/run"),
        json!({}),
    )
    .await;
    for _ in 0..200 {
        let runs = api.get(&format!("/api/cron/{cron}/runs")).await;
        let latest = runs["items"][0].clone();
        if latest["status"] != "running" {
            return latest;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("cron {cron} never finished");
}

async fn run_uncapped(home: &Path, model: &str) -> Value {
    let log: Log = Arc::default();
    let mock = serve(
        Router::new()
            .route("/v1/messages", post(mock_anthropic))
            .with_state(log.clone()),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("create home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "oauth-mock".to_owned(),
        name: "oauth-mock".to_owned(),
        provider_kind: Provider::Anthropic,
        auth_method: AuthMethod::OAuth,
        default_model: model.to_owned(),
        base_url: Some(mock),
    }];
    config.background_model = Some(rushdino_common::config::BackgroundModel::new(
        "oauth-mock".to_owned(),
        model.to_owned(),
    ));
    config.security.hmac_auth_enabled = true;
    config.limits = LimitsConfig {
        daily_usd_global: Some(0.0),
        ..Default::default()
    };
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "oauth-mock".to_owned(),
        ProfileSecrets {
            access_token: Some("oauth-access-token".to_owned()),
            ..Default::default()
        },
    );
    let api = Signed::new(
        serve(support::build_test_app(home, config, credentials).await).await,
        SECRET,
    );

    let cron = api
        .send(
            reqwest::Method::POST,
            "/api/cron",
            json!({
                "name": "OAuth cron",
                "schedule": {"kind": "every", "interval_seconds": 3600},
                "target": {"kind": "agent_turn", "message": "cron ping", "title": "OAuth cron"},
                "enabled": true
            }),
        )
        .await;
    let cron = cron["id"].as_str().expect("cron id").to_owned();

    let first = run_cron(&api, &cron).await;
    let served_first = log.lock().unwrap().len();
    assert_ne!(
        first["status"], "blocked",
        "zero USD cap applied to OAuth: {first}"
    );
    assert!(
        served_first > 0,
        "first cron turn never reached the provider"
    );
    let second = run_cron(&api, &cron).await;
    let served = log.lock().unwrap().len();
    assert_ne!(
        second["status"], "blocked",
        "zero USD cap applied to OAuth: {second}"
    );
    assert!(
        served > served_first,
        "second cron turn never reached the provider"
    );
    assert!(
        log.lock()
            .unwrap()
            .iter()
            .all(|(auth, _, _)| auth == "Bearer oauth-access-token"),
        "mock was not called with OAuth auth"
    );

    let limits = api.get("/api/limits/today").await;
    let global = &limits["caps"][0];
    assert_eq!(global["capUsd"], 0.0, "{limits}");
    assert_eq!(global["exceeded"], true, "{limits}");
    close(&limits["spentUsd"], 0.0, &limits);
    close(&limits["heldUsd"], 0.0, &limits);
    assert_eq!(limits["calls"]["settled"], served, "{limits}");
    assert_eq!(limits["calls"]["held"], 0, "{limits}");
    assert_eq!(
        limits["tokens"]["prompt"],
        served as i64 * i64::from(OAUTH_PROMPT),
        "{limits}"
    );
    assert_eq!(
        limits["tokens"]["completion"],
        served as i64 * i64::from(OAUTH_COMPLETION),
        "{limits}"
    );

    json!({
        "model": model,
        "priced": rushdino_common::pricing::is_priced("anthropic", model),
        "auth": "oauth",
        "firstCronRun": first,
        "secondCronRun": second,
        "servedCalls": served,
        "limits": limits,
    })
}

#[tokio::test]
async fn oauth_calls_are_recorded_but_never_capped() {
    assert!(
        !rushdino_common::pricing::is_priced("anthropic", UNPRICED_MODEL),
        "the fixture model must stay unpriced"
    );
    assert!(
        rushdino_common::pricing::is_priced("anthropic", PRICED_OAUTH_MODEL),
        "the fixture model must stay priced"
    );
    let mut artifact = Vec::new();
    for model in [UNPRICED_MODEL, PRICED_OAUTH_MODEL] {
        let home = tempfile::tempdir().expect("temp home");
        artifact.push(run_uncapped(home.path(), model).await);
    }
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("oauth_uncapped.json");
    std::fs::write(&path, serde_json::to_string_pretty(&artifact).unwrap())
        .expect("write artifact");
}
