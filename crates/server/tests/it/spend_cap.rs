//! A mock provider reports usage that crosses `[limits] daily_usd_global`
//! during a Plan run. The Plan pauses with `budget_exhausted`, a cron turn is
//! skipped with a recorded reason, an interactive turn still answers with a
//! `budgetExceeded` warning over WebSocket and HTTP, and `/api/limits/today`
//! equals the cost of every call the mock served, knowledge-graph extraction
//! included. Raising the cap and resuming finishes the Plan.
//! Writes the timeline to `$CARGO_TARGET_TMPDIR/spend_cap.json`.
//!
//! Failure modes this guards:
//! - an LLM path bypasses the ledger, so shown spend is below real spend;
//! - estimated usage is settled as actual usage;
//! - a denied Plan node fails the Plan instead of pausing it, or pauses it
//!   without a `plan_paused` control Span under the Plan run;
//! - Resume or availableActions only accept the operator `paused` reason;
//! - the cap is read once at startup, so raising it does not unblock work;
//! - cron still reaches the provider at the cap, or skips without a reason;
//! - interactive turns are refused at the cap or lose the warning;
//! - knowledge-graph extraction reaches the provider without a reservation.
use crate::support;

use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use axum::{extract::State, routing::post, Json, Router};
use rushdino_common::{
    config::{AuthMethod, LimitsConfig, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use support::{
    server::wait_until,
    signed::{serve, Signed},
    two_part_plan::{plan_graph, text_of, verification},
};

const MODEL: &str = "gpt-6-astra";
const SECRET: &str = "spend-cap-operator-secret";
const INITIAL_CAP_USD: f64 = 0.72;
const INPUT_USD_PER_TOKEN: f64 = 10.0 / 1_000_000.0;
const OUTPUT_USD_PER_TOKEN: f64 = 50.0 / 1_000_000.0;

#[derive(Default)]
struct Served {
    calls: Vec<(String, u32, u32)>,
}

impl Served {
    fn cost(&self) -> f64 {
        self.calls
            .iter()
            .map(|(_, prompt, completion)| {
                f64::from(*prompt) * INPUT_USD_PER_TOKEN
                    + f64::from(*completion) * OUTPUT_USD_PER_TOKEN
            })
            .sum()
    }

    fn count(&self, label: &str) -> usize {
        self.calls.iter().filter(|(l, _, _)| l == label).count()
    }
}

type Log = Arc<Mutex<Served>>;

enum Reply {
    Text(String),
    Tool(Value),
}

async fn mock_completions(State(log): State<Log>, Json(body): Json<Value>) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let system = messages.first().map(text_of).unwrap_or_default();
    let last = messages.last().cloned().unwrap_or_default();
    let last_user = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .map(text_of)
        .unwrap_or_default();

    let (label, reply, prompt, completion) = if system.contains("Extract factual triples") {
        (
            "kg",
            Reply::Text(json!({"triples": []}).to_string()),
            500,
            50,
        )
    } else if system.contains("isolated plan node") {
        if last_user.contains("Evaluate every success criterion") {
            ("verify", Reply::Text(verification(&last_user)), 1_000, 100)
        } else if last_user.contains("Write part A.") {
            (
                "node-a",
                Reply::Text("Part A: the opening.".into()),
                20_000,
                10_000,
            )
        } else {
            (
                "node-b",
                Reply::Text("Part B: the closing.".into()),
                1_000,
                100,
            )
        }
    } else if last["role"] == "tool" {
        ("chat", Reply::Text("Plan drafted.".into()), 1_000, 100)
    } else if last_user.contains("draft plan") {
        (
            "chat",
            Reply::Tool(json!({"action": "create", "graph": plan_graph()})),
            1_000,
            100,
        )
    } else if last_user.contains("cron ping") {
        ("cron", Reply::Text("cron done".into()), 1_000, 100)
    } else {
        ("chat", Reply::Text("Still here.".into()), 1_000, 100)
    };
    log.lock()
        .unwrap()
        .calls
        .push((label.to_owned(), prompt, completion));

    let delta = match reply {
        Reply::Text(content) => json!({
            "id": "x", "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"content": content}, "finish_reason": "stop"}],
        }),
        Reply::Tool(arguments) => json!({
            "id": "x", "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"tool_calls": [{
                "index": 0, "id": "call_plan", "type": "function",
                "function": {"name": "plan", "arguments": arguments.to_string()},
            }]}, "finish_reason": "tool_calls"}],
        }),
    };
    let usage = json!({
        "id": "x", "object": "chat.completion.chunk", "choices": [],
        "usage": {"prompt_tokens": prompt, "completion_tokens": completion, "total_tokens": prompt + completion},
    });
    format!("data: {delta}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

fn assert_ledger_matches(limits: &Value, log: &Log) {
    let served = log.lock().unwrap().cost();
    let global = &limits["caps"][0];
    assert_eq!(global["scope"], "global", "{limits}");
    let spent = limits["spentUsd"].as_f64().expect("spentUsd");
    assert!(
        (spent - served).abs() < 1e-6,
        "ledger spend {spent} != served {served}: {limits}"
    );
    assert_eq!(limits["heldUsd"].as_f64(), Some(0.0), "{limits}");
    assert!(
        (global["usedUsd"].as_f64().unwrap() - served).abs() < 1e-6,
        "{limits}"
    );
}

async fn run(home: &Path) -> Value {
    let log: Log = Arc::default();
    let mock = serve(
        Router::new()
            .route("/v1/chat/completions", post(mock_completions))
            .with_state(log.clone()),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("create home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "spend-mock".to_owned(),
        name: "spend-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        default_model: MODEL.to_owned(),
        base_url: Some(format!("{mock}/v1")),
    }];
    config.background_model = Some(rushdino_common::config::BackgroundModel::new(
        "spend-mock".to_owned(),
        MODEL.to_owned(),
    ));
    config.security.hmac_auth_enabled = true;
    config.knowledge_graph.enabled = true;
    config.limits = LimitsConfig {
        daily_usd_global: Some(INITIAL_CAP_USD),
        ..Default::default()
    };
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "spend-mock".to_owned(),
        ProfileSecrets {
            api_key: Some("test-key".to_owned()),
            access_token: None,
            refresh_token: None,
            token_expires_at: None,
        },
    );
    let app = support::build_test_app(home, config, credentials).await;
    let api = Signed::new(serve(app).await, SECRET);

    let cron = api
        .send(
            reqwest::Method::POST,
            "/api/cron",
            json!({
                "name": "Budget cron",
                "schedule": {"kind": "every", "interval_seconds": 3600},
                "target": {"kind": "agent_turn", "message": "cron ping", "title": "Budget cron"},
                "enabled": true
            }),
        )
        .await;
    let cron_id = cron["id"].as_str().expect("cron id").to_owned();

    api.turn("desktop", "draft plan").await;
    let plans = api.get("/api/plans").await;
    let plan = plans["items"][0]["planId"]
        .as_str()
        .expect("plan id")
        .to_owned();
    let version = plans["items"][0]["planVersion"].clone();
    api.send(
        reqwest::Method::POST,
        &format!("/api/plans/{plan}/commands"),
        json!({"action": "start", "commandId": "spend-start", "expectedVersion": version}),
    )
    .await;

    let paused = api.wait_for_plan(&plan, "waiting_for_input").await;
    let kg_before_cap = log.lock().unwrap().count("kg");
    assert!(kg_before_cap > 0, "knowledge graph extraction never ran");
    assert_eq!(paused["reason"], "budget_exhausted", "{paused}");
    assert!(
        paused["availableActions"]
            .as_array()
            .unwrap()
            .contains(&json!("resume")),
        "{paused}"
    );
    let pause_span = wait_until("the plan_paused control span", || async {
        let plan_trace = api.get(&format!("/api/traces/trace_{plan}")).await;
        plan_trace["spans"]
            .as_array()
            .unwrap()
            .iter()
            .find(|span| span["kind"] == "control" && span["name"] == "plan_paused")
            .cloned()
    })
    .await;
    assert_eq!(
        pause_span["attributes"]["reason"], "budget_exhausted",
        "{pause_span}"
    );
    assert_eq!(pause_span["planId"], plan.as_str(), "{pause_span}");
    assert_eq!(
        pause_span["parentSpanId"],
        format!("plan_run_{plan}"),
        "{pause_span}"
    );
    let attempts = paused["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 1, "node b must not start: {paused}");
    assert_eq!(attempts[0]["status"], "succeeded", "{paused}");

    api.send(
        reqwest::Method::POST,
        &format!("/api/cron/{cron_id}/run"),
        json!({}),
    )
    .await;
    let runs = api.get(&format!("/api/cron/{cron_id}/runs")).await;
    let cron_run = runs["items"][0].clone();
    assert_eq!(cron_run["status"], "blocked", "{runs}");
    assert!(
        cron_run["error"]
            .as_str()
            .is_some_and(|error| error.contains("budget_exceeded")),
        "{runs}"
    );
    assert_eq!(
        log.lock().unwrap().count("cron"),
        0,
        "cron reached the provider"
    );

    let warned = api.turn("desktop", "hello again").await;
    assert_eq!(warned["budgetExceeded"], true, "{warned}");
    assert_eq!(warned["content"], "Still here.", "{warned}");

    let over_http = api
        .send(
            reqwest::Method::POST,
            "/api/chat",
            json!({"message": "hello over http", "conversation_id": "desktop"}),
        )
        .await;
    assert_eq!(over_http["budgetExceeded"], true, "{over_http}");
    assert_eq!(over_http["content"], "Still here.", "{over_http}");
    assert_eq!(
        log.lock().unwrap().count("kg"),
        kg_before_cap,
        "background extraction reached the provider past the cap"
    );

    let at_cap = api.get("/api/limits/today").await;
    assert_eq!(at_cap["caps"][0]["capUsd"], INITIAL_CAP_USD, "{at_cap}");
    assert_eq!(at_cap["caps"][0]["exceeded"], true, "{at_cap}");
    assert_ledger_matches(&at_cap, &log);

    api.send(
        reqwest::Method::PATCH,
        "/api/config",
        json!({"limits": {"daily_usd_global": 100.0}}),
    )
    .await;
    let resume = api.send(reqwest::Method::POST, &format!("/api/plans/{plan}/commands"),
        json!({"action": "resume", "commandId": "spend-resume", "expectedVersion": paused["planVersion"]}),
    )
    .await;
    assert_eq!(resume["state"], "executing", "{resume}");
    let completed = api.wait_for_plan(&plan, "completed").await;
    assert_eq!(completed["reason"], "criteria_verified", "{completed}");

    let after = api.get("/api/limits/today").await;
    assert_eq!(after["caps"][0]["exceeded"], false, "{after}");
    assert_ledger_matches(&after, &log);

    let served = log.lock().unwrap();
    json!({
        "planId": plan,
        "pausedPlan": {"state": paused["state"], "reason": paused["reason"], "availableActions": paused["availableActions"]},
        "pauseSpan": pause_span,
        "cronRun": cron_run,
        "interactiveWarning": {"websocket": warned["budgetExceeded"], "http": over_http["budgetExceeded"]},
        "limitsAtCap": at_cap,
        "resumedPlan": {"state": completed["state"], "reason": completed["reason"]},
        "limitsAfterResume": after,
        "servedCalls": served.calls.iter().map(|(label, prompt, completion)| json!({"label": label, "promptTokens": prompt, "completionTokens": completion})).collect::<Vec<_>>(),
        "servedCostUsd": served.cost(),
    })
}

#[tokio::test]
async fn global_daily_cap_pauses_plans_skips_cron_and_warns_interactive_turns() {
    let home = tempfile::tempdir().expect("temp home");
    let artifact = run(home.path()).await;
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("spend_cap.json");
    std::fs::write(&path, serde_json::to_string_pretty(&artifact).unwrap())
        .expect("write artifact");
}
