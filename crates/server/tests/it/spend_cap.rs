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
//! - a denied Plan node fails the Plan instead of pausing it;
//! - Resume or availableActions only accept the operator `paused` reason;
//! - the cap is read once at startup, so raising it does not unblock work;
//! - cron still reaches the provider at the cap, or skips without a reason;
//! - interactive turns are refused at the cap or lose the warning;
//! - knowledge-graph extraction reaches the provider without a reservation.
use crate::support;

use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{extract::State, routing::post, Json, Router};
use futures::{SinkExt, StreamExt};
use rushdino_common::{
    config::{AuthMethod, LimitsConfig, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use rushdino_security::auth_hmac::{canonical_message, compute_hmac};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
};

const MODEL: &str = "gpt-6-astra";
const SECRET: &str = "spend-cap-operator-secret";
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

fn text_of(message: &Value) -> String {
    match &message["content"] {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    }
}

fn plan_graph() -> Value {
    json!({
        "schemaVersion": 2,
        "objective": "Write a two-part note",
        "criteria": ["Part A is written", "Part B is written"],
        "maxConcurrency": 1,
        "nodes": [
            {"id": "a", "capability": "agent", "instructions": "Write part A.", "dependsOn": [], "inputs": [], "outputs": ["part-a"], "timeoutSeconds": 60, "maxAttempts": 1},
            {"id": "b", "capability": "agent", "instructions": "Write part B.", "dependsOn": ["a"], "inputs": ["part-a"], "outputs": ["part-b"], "timeoutSeconds": 60, "maxAttempts": 1}
        ]
    })
}

fn verification(user: &str) -> String {
    let request: Value = serde_json::from_str(user).expect("node request JSON");
    let outputs = request["inputs"]["outputs"].as_object().expect("outputs");
    let criteria: Vec<Value> = request["criteria"]
        .as_array()
        .expect("criteria")
        .iter()
        .map(|criterion| {
            let node = if criterion.as_str().unwrap_or_default().contains("Part A") {
                "a"
            } else {
                "b"
            };
            json!({
                "criterion": criterion,
                "passed": true,
                "evidence": [{"nodeId": node, "quote": outputs[node]}],
            })
        })
        .collect();
    json!({"passed": true, "criteria": criteria, "summary": "Both parts are written."}).to_string()
}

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

async fn serve(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    format!("http://{addr}")
}

fn authorization(method: &str, path: &str, body: &[u8]) -> String {
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock after epoch")
        .as_secs();
    let nonce = uuid::Uuid::new_v4().to_string();
    let signature = compute_hmac(
        SECRET.as_bytes(),
        &canonical_message(timestamp, &nonce, method, path, body),
    );
    format!("HMAC-SHA256 {timestamp}.{nonce}.{signature}")
}

async fn turn(base: &str, message: &str) -> Value {
    let ws_url = base.replacen("http://", "ws://", 1) + "/api/ws/chat";
    let mut request = ws_url.into_client_request().expect("websocket request");
    request.headers_mut().insert(
        "authorization",
        authorization("GET", "/api/ws/chat", b"").parse().unwrap(),
    );
    let (mut socket, _) = connect_async(request).await.expect("connect websocket");
    socket
        .send(Message::Text(
            json!({"conversation_id": "desktop", "message": message}).to_string(),
        ))
        .await
        .expect("send chat");
    let reply = tokio::time::timeout(Duration::from_secs(20), async {
        while let Some(Ok(frame)) = socket.next().await {
            let Message::Text(text) = frame else { continue };
            let payload: Value = serde_json::from_str(&text).unwrap_or_default();
            match payload["type"].as_str() {
                Some("assistant_message") if payload.get("plan_id").is_none() => return payload,
                Some("error") => panic!("chat failed: {payload}"),
                _ => {}
            }
        }
        panic!("socket closed before the reply");
    })
    .await
    .expect("reply within timeout");
    let _ = socket.close(None).await;
    reply
}

fn path_of(url: &str) -> String {
    let path = url.splitn(4, '/').nth(3).unwrap_or_default();
    format!("/{}", path.split('?').next().unwrap_or_default())
}

async fn get(client: &reqwest::Client, url: String) -> Value {
    let response = client
        .get(&url)
        .header("authorization", authorization("GET", &path_of(&url), b""))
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

async fn send(
    client: &reqwest::Client,
    method: reqwest::Method,
    url: String,
    body: Value,
) -> Value {
    let bytes = serde_json::to_vec(&body).expect("serialize body");
    let response = client
        .request(method.clone(), &url)
        .header("content-type", "application/json")
        .header(
            "authorization",
            authorization(method.as_str(), &path_of(&url), &bytes),
        )
        .body(bytes)
        .send()
        .await
        .expect("request");
    let status = response.status();
    let body: Value = response.json().await.unwrap_or(Value::Null);
    assert!(status.is_success(), "{url}: {status} {body}");
    body
}

async fn wait_for_plan(client: &reqwest::Client, base: &str, plan: &str, state: &str) -> Value {
    for _ in 0..200 {
        let detail = get(client, format!("{base}/api/plans/{plan}")).await;
        if detail["state"] == state {
            return detail;
        }
        assert!(
            !matches!(
                detail["state"].as_str(),
                Some("failed" | "cancelled" | "unknown")
            ),
            "plan ended early: {detail}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("plan {plan} never reached {state}");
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
    config.default_profile_id = Some("spend-mock".to_owned());
    config.security.hmac_auth_enabled = true;
    config.knowledge_graph.enabled = true;
    config.limits = LimitsConfig {
        daily_usd_global: Some(0.5),
        ..LimitsConfig::default()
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
    let base = serve(app).await;
    let client = reqwest::Client::new();

    let cron = send(
        &client,
        reqwest::Method::POST,
        format!("{base}/api/cron"),
        json!({
            "name": "Budget cron",
            "schedule": {"kind": "every", "interval_seconds": 3600},
            "target": {"kind": "agent_turn", "message": "cron ping", "title": "Budget cron"},
            "enabled": true
        }),
    )
    .await;
    let cron_id = cron["id"].as_str().expect("cron id").to_owned();

    turn(&base, "draft plan").await;
    let plans = get(&client, format!("{base}/api/plans")).await;
    let plan = plans["items"][0]["planId"]
        .as_str()
        .expect("plan id")
        .to_owned();
    let version = plans["items"][0]["planVersion"].clone();
    send(
        &client,
        reqwest::Method::POST,
        format!("{base}/api/plans/{plan}/commands"),
        json!({"action": "start", "commandId": "spend-start", "expectedVersion": version}),
    )
    .await;

    let paused = wait_for_plan(&client, &base, &plan, "waiting_for_input").await;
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
    let attempts = paused["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 1, "node b must not start: {paused}");
    assert_eq!(attempts[0]["status"], "succeeded", "{paused}");

    send(
        &client,
        reqwest::Method::POST,
        format!("{base}/api/cron/{cron_id}/run"),
        json!({}),
    )
    .await;
    let runs = get(&client, format!("{base}/api/cron/{cron_id}/runs")).await;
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

    let warned = turn(&base, "hello again").await;
    assert_eq!(warned["budgetExceeded"], true, "{warned}");
    assert_eq!(warned["content"], "Still here.", "{warned}");

    let over_http = send(
        &client,
        reqwest::Method::POST,
        format!("{base}/api/chat"),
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

    let at_cap = get(&client, format!("{base}/api/limits/today")).await;
    assert_eq!(at_cap["caps"][0]["capUsd"], 0.5, "{at_cap}");
    assert_eq!(at_cap["caps"][0]["exceeded"], true, "{at_cap}");
    assert_ledger_matches(&at_cap, &log);

    send(
        &client,
        reqwest::Method::PATCH,
        format!("{base}/api/config"),
        json!({"limits": {"daily_usd_global": 100.0}}),
    )
    .await;
    let resume = send(
        &client,
        reqwest::Method::POST,
        format!("{base}/api/plans/{plan}/commands"),
        json!({"action": "resume", "commandId": "spend-resume", "expectedVersion": paused["planVersion"]}),
    )
    .await;
    assert_eq!(resume["state"], "executing", "{resume}");
    let completed = wait_for_plan(&client, &base, &plan, "completed").await;
    assert_eq!(completed["reason"], "criteria_verified", "{completed}");

    let after = get(&client, format!("{base}/api/limits/today")).await;
    assert_eq!(after["caps"][0]["exceeded"], false, "{after}");
    assert_ledger_matches(&after, &log);

    let served = log.lock().unwrap();
    json!({
        "planId": plan,
        "pausedPlan": {"state": paused["state"], "reason": paused["reason"], "availableActions": paused["availableActions"]},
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
