//! Per-Project USD caps and token caps.
//!
//! `two_projects_*`: two Plans run at once, each linked to its own Project.
//! Project A has a 0.5 USD override; Project B falls back to
//! `daily_usd_per_project`. A's first node crosses A's cap, so only Plan A
//! pauses with `budget_exhausted` while Plan B completes. `/api/limits/today`
//! attributes each Plan's node spend to its Project. Clearing A's override
//! lets A resume and finish. Writes `$CARGO_TARGET_TMPDIR/project_caps.json`.
//!
//! `oauth_unpriced_*`: an Anthropic OAuth mock serving an unpriced model runs
//! under a zero USD cap, which does not apply to it; the token cap does. The
//! first cron turn runs, crosses `daily_tokens_global`, and the second is
//! skipped without reaching the provider. Writes
//! `$CARGO_TARGET_TMPDIR/token_cap.json`.
//!
//! Failure modes this guards:
//! - a Project's cap pauses Plans of other Projects, or the global scope;
//! - Plan node spend is not attributed to the Plan's Project;
//! - the per-Project default is ignored when a Project has no override;
//! - clearing an override keeps the old cap;
//! - OAuth or unpriced calls are checked against the USD cap, or not at all;
//! - token usage is not counted from settled provider usage.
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
    config.default_profile_id = Some("caps-mock".to_owned());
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
            "model": UNPRICED_MODEL, "stop_reason": "end_turn",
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

async fn run_token_cap(home: &Path) -> Value {
    assert!(
        !rushdino_common::pricing::is_priced("anthropic", UNPRICED_MODEL),
        "the fixture model must stay unpriced"
    );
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
        default_model: UNPRICED_MODEL.to_owned(),
        base_url: Some(mock),
    }];
    config.default_profile_id = Some("oauth-mock".to_owned());
    config.security.hmac_auth_enabled = true;
    config.limits = LimitsConfig {
        daily_usd_global: Some(0.0),
        daily_tokens_global: Some(5_000),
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
                "name": "Token cron",
                "schedule": {"kind": "every", "interval_seconds": 3600},
                "target": {"kind": "agent_turn", "message": "cron ping", "title": "Token cron"},
                "enabled": true
            }),
        )
        .await;
    let cron = cron["id"].as_str().expect("cron id").to_owned();

    let first = run_cron(&api, &cron).await;
    assert_ne!(
        first["status"], "blocked",
        "zero USD cap applied to OAuth: {first}"
    );
    let served_first = log.lock().unwrap().len();
    assert!(
        served_first > 0,
        "first cron turn never reached the provider"
    );
    assert!(
        log.lock()
            .unwrap()
            .iter()
            .all(|(auth, _, _)| auth == "Bearer oauth-access-token"),
        "mock was not called with OAuth auth"
    );

    let over = api.get("/api/limits/today").await;
    let global = &over["caps"][0];
    let served_tokens = served_first as i64 * i64::from(OAUTH_PROMPT + OAUTH_COMPLETION);
    assert_eq!(global["capTokens"], 5_000, "{over}");
    assert_eq!(global["usedTokens"], served_tokens, "{over}");
    assert_eq!(global["tokensExceeded"], true, "{over}");
    assert_eq!(over["tokens"]["metered"], served_tokens, "{over}");
    close(&over["spentUsd"], 0.0, &over);

    let second = run_cron(&api, &cron).await;
    assert_eq!(second["status"], "blocked", "{second}");
    assert!(
        second["error"]
            .as_str()
            .is_some_and(|error| error.contains("budget_exceeded")),
        "{second}"
    );
    assert_eq!(
        log.lock().unwrap().len(),
        served_first,
        "cron reached the provider past the token cap"
    );

    json!({
        "model": UNPRICED_MODEL,
        "auth": "oauth",
        "firstCronRun": first,
        "limitsAfterFirstRun": over,
        "secondCronRun": second,
        "servedCalls": served_first,
    })
}

#[tokio::test]
async fn oauth_unpriced_provider_is_stopped_by_the_token_cap() {
    let home = tempfile::tempdir().expect("temp home");
    let artifact = run_token_cap(home.path()).await;
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("token_cap.json");
    std::fs::write(&path, serde_json::to_string_pretty(&artifact).unwrap())
        .expect("write artifact");
}
