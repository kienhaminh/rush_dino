//! A mock provider reports usage that crosses `[limits] daily_usd_global`
//! during a Workflow run. The Workflow pauses with `budget_exhausted`, a cron turn is
//! skipped with a recorded reason, an interactive turn still answers with a
//! `budgetExceeded` warning over WebSocket and HTTP, and `/api/limits/today`
//! equals the cost of every call the mock served, knowledge-graph extraction
//! included. Raising the cap and resuming finishes the Workflow.
//! Writes the timeline to `$CARGO_TARGET_TMPDIR/spend_cap.json`.
//!
//! Failure modes this guards:
//! - an LLM path bypasses the ledger, so shown spend is below real spend;
//! - estimated usage is settled as actual usage;
//! - a denied Workflow node fails the Workflow instead of pausing it, or pauses it
//!   without a `workflow_paused` control Span under the Workflow run;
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
    two_part_workflow::{text_of, verification, workflow_graph},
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
    } else if system.contains("isolated workflow node") {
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
        ("chat", Reply::Text("Workflow drafted.".into()), 1_000, 100)
    } else if last_user.contains("draft workflow") {
        (
            "chat",
            Reply::Tool(json!({"action": "create", "graph": workflow_graph()})),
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
                "function": {"name": "workflow", "arguments": arguments.to_string()},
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

    api.turn("desktop", "draft workflow").await;
    let workflows = api.get("/api/workflows").await;
    let workflow = workflows["items"][0]["workflowId"]
        .as_str()
        .expect("workflow id")
        .to_owned();
    let version = workflows["items"][0]["workflowVersion"].clone();
    api.send(
        reqwest::Method::POST,
        &format!("/api/workflows/{workflow}/commands"),
        json!({"action": "start", "commandId": "spend-start", "expectedVersion": version}),
    )
    .await;

    let paused = api.wait_for_workflow(&workflow, "waiting_for_input").await;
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
    let pause_span = wait_until("the workflow_paused control span", || async {
        let workflow_trace = api.get(&format!("/api/traces/trace_{workflow}")).await;
        workflow_trace["spans"]
            .as_array()
            .unwrap()
            .iter()
            .find(|span| span["kind"] == "control" && span["name"] == "workflow_paused")
            .cloned()
    })
    .await;
    assert_eq!(
        pause_span["attributes"]["reason"], "budget_exhausted",
        "{pause_span}"
    );
    assert_eq!(pause_span["workflowId"], workflow.as_str(), "{pause_span}");
    assert_eq!(
        pause_span["parentSpanId"],
        format!("plan_run_{workflow}"),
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
    let resume = api.send(reqwest::Method::POST, &format!("/api/workflows/{workflow}/commands"),
        json!({"action": "resume", "commandId": "spend-resume", "expectedVersion": paused["workflowVersion"]}),
    )
    .await;
    assert_eq!(resume["state"], "executing", "{resume}");
    let completed = api.wait_for_workflow(&workflow, "completed").await;
    assert_eq!(completed["reason"], "criteria_verified", "{completed}");

    let after = api.get("/api/limits/today").await;
    assert_eq!(after["caps"][0]["exceeded"], false, "{after}");
    assert_ledger_matches(&after, &log);

    let served = log.lock().unwrap();
    json!({
        "workflowId": workflow,
        "pausedWorkflow": {"state": paused["state"], "reason": paused["reason"], "availableActions": paused["availableActions"]},
        "pauseSpan": pause_span,
        "cronRun": cron_run,
        "interactiveWarning": {"websocket": warned["budgetExceeded"], "http": over_http["budgetExceeded"]},
        "limitsAtCap": at_cap,
        "resumedWorkflow": {"state": completed["state"], "reason": completed["reason"]},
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

mod resolved_identity {
    use super::*;
    use axum::{extract::Path as UrlPath, http::header, response::IntoResponse};
    use sqlx::Row;

    const API_MODEL: &str = "gpt-6-luna";
    const OAUTH_MODEL: &str = "claude-haiku-4-5-20251001";
    type Calls = Arc<Mutex<Vec<Value>>>;

    async fn provider(
        State(calls): State<Calls>,
        UrlPath(profile): UrlPath<String>,
        Json(body): Json<Value>,
    ) -> axum::response::Response {
        let anthropic = body.get("system").is_some();
        let messages = body["messages"].as_array().unwrap();
        let user = messages
            .iter()
            .filter(|message| message["role"] == "user")
            .flat_map(|message| {
                message["content"].as_array().map_or_else(
                    || vec![text_of(message)],
                    |blocks| {
                        blocks
                            .iter()
                            .filter_map(|block| block["text"].as_str().map(str::to_owned))
                            .collect()
                    },
                )
            })
            .rev()
            .find(|text| !text.starts_with("[runtime context"))
            .unwrap_or_default();
        let system = if anthropic {
            body["system"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|block| block["text"].as_str())
                .collect::<String>()
        } else {
            messages.first().map(text_of).unwrap_or_default()
        };
        let node = system.contains("isolated workflow node")
            && serde_json::from_str::<Value>(&user)
                .ok()
                .is_some_and(|input| input.get("instructions").is_some());
        calls.lock().unwrap().push(json!({
            "profile": profile, "provider": if anthropic { "anthropic" } else { "openai" },
            "model": body["model"], "node": node, "user": user,
        }));
        let answered = messages.last().is_some_and(|message| {
            message["role"] == "tool"
                || message["content"]
                    .as_array()
                    .and_then(|blocks| blocks.last())
                    .is_some_and(|block| block["type"] == "tool_result")
        });
        let reply = if node {
            Reply::Text(if user.contains("Evaluate every success criterion") {
                verification(&user)
            } else if user.contains("Write part A.") {
                "Part A: the opening.".into()
            } else {
                "Part B: the closing.".into()
            })
        } else if user.contains("draft identity workflow") && !answered {
            let mut graph = workflow_graph();
            for marker in ["HELD_ROUTE", "FREE_ROUTE"] {
                if user.contains(marker) {
                    graph["nodes"][0]["instructions"] = json!(format!("Write part A. {marker}"));
                }
            }
            Reply::Tool(json!({"action": "create", "graph": graph}))
        } else {
            Reply::Text("Identity run done.".into())
        };
        if anthropic {
            let content = match reply {
                Reply::Text(text) => json!({"type": "text", "text": text}),
                Reply::Tool(input) => {
                    json!({"type": "tool_use", "id": "identity_plan", "name": "workflow", "input": input})
                }
            };
            if body["stream"] != true {
                return Json(json!({"content": [content], "stop_reason": "end_turn", "usage": {"input_tokens": 10, "output_tokens": 2}})).into_response();
            }
            let delta = if content["type"] == "tool_use" {
                json!({"type": "input_json_delta", "partial_json": content["input"].to_string()})
            } else {
                json!({"type": "text_delta", "text": content["text"]})
            };
            let start = if content["type"] == "tool_use" {
                json!({"type": "tool_use", "id": "identity_plan", "name": "workflow", "input": {}})
            } else {
                json!({"type": "text", "text": ""})
            };
            let events = [
                json!({"type": "message_start", "message": {"usage": {"input_tokens": 10}}}),
                json!({"type": "content_block_start", "index": 0, "content_block": start}),
                json!({"type": "content_block_delta", "index": 0, "delta": delta}),
                json!({"type": "content_block_stop", "index": 0}),
                json!({"type": "message_delta", "usage": {"output_tokens": 2}}),
                json!({"type": "message_stop"}),
            ];
            return (
                [(header::CONTENT_TYPE, "text/event-stream")],
                events
                    .iter()
                    .map(|event| format!("data: {event}\n\n"))
                    .collect::<String>(),
            )
                .into_response();
        }
        let delta = match reply {
            Reply::Text(content) => json!({"content": content}),
            Reply::Tool(arguments) => {
                json!({"tool_calls": [{"index": 0, "id": "identity_plan", "type": "function", "function": {"name": "workflow", "arguments": arguments.to_string()}}]})
            }
        };
        let finish = if delta.get("tool_calls").is_some() {
            "tool_calls"
        } else {
            "stop"
        };
        let chunk = json!({"id": "x", "object": "chat.completion.chunk", "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]});
        let usage = json!({"id": "x", "object": "chat.completion.chunk", "choices": [], "usage": {"prompt_tokens": 10, "completion_tokens": 2, "total_tokens": 12}});
        (
            [(header::CONTENT_TYPE, "text/event-stream")],
            format!("data: {chunk}\n\ndata: {usage}\n\ndata: [DONE]\n\n"),
        )
            .into_response()
    }

    async fn jev(Json(body): Json<Value>) -> Json<Value> {
        let answers = body["questions"]
            .as_object()
            .unwrap()
            .keys()
            .map(|key| {
                let answer = match key.as_str() {
                    "model_tier" => json!({"type": "choice", "choice": "deep"}),
                    "reasoning_effort" => json!({"type": "choice", "choice": "high"}),
                    _ => json!({"type": "noul", "noul": 1.0}),
                };
                (key.clone(), answer)
            })
            .collect::<serde_json::Map<_, _>>();
        Json(json!({"answers": answers}))
    }

    #[derive(Clone, Default)]
    struct HeldRoute {
        started: Arc<std::sync::atomic::AtomicBool>,
        release: Arc<tokio::sync::Notify>,
    }

    async fn held_jev(State(route): State<HeldRoute>, Json(body): Json<Value>) -> Json<Value> {
        if body["questions"].get("model_tier").is_some()
            && body["state"]["query"]
                .as_str()
                .is_some_and(|query| query.contains("HELD_ROUTE"))
        {
            route
                .started
                .store(true, std::sync::atomic::Ordering::SeqCst);
            route.release.notified().await;
        }
        jev(Json(body)).await
    }

    async fn start_case(
        home: &Path,
        base: &str,
        subscription_engine: bool,
        picked_subscription: bool,
        cap: f64,
        jev_endpoint: Option<&str>,
    ) -> (Signed, Option<support::server::ServerProcess>) {
        rushdino_common::init::ensure_rushdino_dir_at(home).unwrap();
        let mut config = AppConfig::load_from_path(&home.join("config.toml")).unwrap();
        let profile = |id: &str, subscription: bool| ProviderProfile {
            id: id.into(),
            name: id.into(),
            provider_kind: if subscription {
                Provider::Anthropic
            } else {
                Provider::OpenAI
            },
            auth_method: if subscription {
                AuthMethod::OAuth
            } else {
                AuthMethod::ApiKey
            },
            default_model: if subscription {
                OAUTH_MODEL
            } else if id == "engine" {
                MODEL
            } else {
                API_MODEL
            }
            .into(),
            base_url: Some(if subscription {
                format!("{base}/{id}")
            } else {
                format!("{base}/{id}/v1")
            }),
        };
        config.profiles = vec![
            profile("engine", subscription_engine),
            profile("picked", picked_subscription),
        ];
        config.knowledge_graph.enabled = false;
        config.security.hmac_auth_enabled = true;
        config.limits.daily_usd_global = Some(cap);
        let mut credentials = CredentialsConfig {
            api_secret: Some(SECRET.into()),
            typesafe_api_key: jev_endpoint.map(|_| "identity-jev-key".into()),
            ..Default::default()
        };
        for profile in &config.profiles {
            credentials.profiles.insert(
                profile.id.clone(),
                if profile.auth_method == AuthMethod::OAuth {
                    ProfileSecrets {
                        access_token: Some("identity-access-token".into()),
                        token_expires_at: Some(4_102_444_800),
                        ..Default::default()
                    }
                } else {
                    ProfileSecrets {
                        api_key: Some("identity-api-key".into()),
                        ..Default::default()
                    }
                },
            );
        }
        if let Some(endpoint) = jev_endpoint {
            let port = std::net::TcpListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap()
                .port();
            config.host = "127.0.0.1".into();
            config.port = port;
            config.save_to_path(&home.join("config.toml")).unwrap();
            credentials
                .save_to_path(&home.join("credentials.toml"))
                .unwrap();
            let server = support::server::start_server_with_env(
                home,
                port,
                SECRET,
                &[("TYPESAFE_ENDPOINT", endpoint)],
            )
            .await;
            (Signed::new(server.api.base.clone(), SECRET), Some(server))
        } else {
            let app = support::build_test_app(home, config, credentials).await;
            (Signed::new(serve(app).await, SECRET), None)
        }
    }

    async fn run_case(
        subscription_engine: bool,
        picked_subscription: bool,
        cap: f64,
        routed: bool,
    ) -> Value {
        let home = tempfile::tempdir().expect("identity home");
        let calls: Calls = Arc::default();
        let base = serve(
            Router::new()
                .route("/:profile/v1/chat/completions", post(provider))
                .route("/:profile/v1/messages", post(provider))
                .route("/jev", post(jev))
                .with_state(calls.clone()),
        )
        .await;
        let endpoint = routed.then(|| format!("{base}/jev"));
        let (api, _server) = start_case(
            home.path(),
            &base,
            subscription_engine,
            picked_subscription,
            cap,
            endpoint.as_deref(),
        )
        .await;
        let drafted = api
            .turn_with(
                "desktop",
                "draft identity workflow",
                json!({"profile_id": "picked"}),
            )
            .await;
        let workflows = api.get("/api/workflows").await;
        let workflow = workflows["items"][0]["workflowId"]
            .as_str()
            .unwrap_or_else(|| {
                panic!(
                    "draft workflow missing: {drafted} {workflows}; calls: {:?}",
                    calls.lock().unwrap()
                )
            });
        api.turn_with(
            "desktop",
            "switch after drafting",
            json!({"profile_id": "engine"}),
        )
        .await;
        api.post(&format!("/api/workflows/{workflow}/commands"), json!({"action": "start", "commandId": "identity-start", "expectedVersion": workflows["items"][0]["workflowVersion"]})).await;
        let denied = !picked_subscription && cap == 0.0;
        let state = if denied {
            "waiting_for_input"
        } else {
            "completed"
        };
        let detail = api.wait_for_workflow(workflow, state).await;
        let served_nodes = calls
            .lock()
            .unwrap()
            .iter()
            .filter(|call| call["node"] == true)
            .cloned()
            .collect::<Vec<_>>();
        if denied {
            assert_eq!(detail["reason"], "budget_exhausted", "{detail}");
            assert!(
                detail["attempts"].as_array().unwrap().is_empty(),
                "denied Workflow launched: {detail}"
            );
            assert!(
                served_nodes.is_empty(),
                "denied Workflow reached provider: {served_nodes:?}"
            );
        } else {
            let expected_model = if routed {
                MODEL
            } else if picked_subscription {
                OAUTH_MODEL
            } else {
                API_MODEL
            };
            assert_eq!(served_nodes.len(), 3, "{served_nodes:?}");
            assert!(
                served_nodes
                    .iter()
                    .all(|call| call["profile"] == "picked" && call["model"] == expected_model),
                "pinned execution changed: {served_nodes:?}"
            );
        }
        let pool = support::server::open_db(home.path()).await;
        let ledger = sqlx::query("SELECT provider,model,metering,status,actual_cost_micro_usd FROM spend_ledger WHERE source_id=? AND origin='workflow_node'").bind(workflow).fetch_all(&pool).await.unwrap().iter().map(|row| json!({
            "provider": row.get::<String, _>("provider"), "model": row.get::<String, _>("model"), "metering": row.get::<String, _>("metering"), "status": row.get::<String, _>("status"), "actualCostMicroUsd": row.get::<Option<i64>, _>("actual_cost_micro_usd"),
        })).collect::<Vec<_>>();
        assert_eq!(ledger.len(), served_nodes.len(), "{ledger:?}");
        for (reservation, call) in ledger.iter().zip(&served_nodes) {
            assert_eq!(reservation["provider"], call["provider"], "{reservation}");
            assert_eq!(reservation["model"], call["model"], "{reservation}");
            assert_eq!(
                reservation["metering"],
                if picked_subscription { "tokens" } else { "usd" },
                "{reservation}"
            );
            assert_eq!(reservation["status"], "completed", "{reservation}");
            assert_eq!(
                reservation["actualCostMicroUsd"],
                if picked_subscription {
                    0
                } else if routed {
                    200
                } else {
                    2
                },
                "{reservation}"
            );
        }
        let trace = if denied {
            Value::Null
        } else {
            wait_until("the resolved Workflow trace identity", || async {
                let trace = api.get(&format!("/api/traces/trace_{workflow}")).await;
                let nodes = trace["spans"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|span| span["kind"] == "node_attempt")
                    .collect::<Vec<_>>();
                (nodes.len() == 3).then_some(trace)
            })
            .await
        };
        if let Some(spans) = trace["spans"].as_array() {
            for span in spans.iter().filter(|span| span["kind"] == "node_attempt") {
                assert_eq!(span["provider"], served_nodes[0]["provider"], "{span}");
                assert_eq!(span["model"], served_nodes[0]["model"], "{span}");
                assert_eq!(
                    span["authMethod"],
                    if picked_subscription {
                        "oauth"
                    } else {
                        "apikey"
                    },
                    "{span}"
                );
            }
        }
        api.turn_with("desktop", "pick for cron", json!({"profile_id": "picked"}))
            .await;
        let cron = api.post("/api/cron", json!({"name": "identity cron", "schedule": {"kind": "at", "run_at": "2099-01-01T00:00:00Z"}, "target": {"kind": "agent_turn", "message": "identity cron marker"}})).await;
        let cron_id = cron["id"].as_str().unwrap();
        api.post(&format!("/api/cron/{cron_id}/run"), json!({}))
            .await;
        let runs = api.get(&format!("/api/cron/{cron_id}/runs")).await;
        assert_eq!(
            runs["items"][0]["status"],
            if denied { "blocked" } else { "ok" },
            "{runs}"
        );
        let served_cron = calls
            .lock()
            .unwrap()
            .iter()
            .filter(|call| {
                call["user"]
                    .as_str()
                    .is_some_and(|user| user.contains("identity cron marker"))
            })
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(served_cron.len(), usize::from(!denied), "{served_cron:?}");
        assert!(
            served_cron.iter().all(|call| call["profile"] == "picked"),
            "{served_cron:?}"
        );
        let limits = api.get("/api/limits/today").await;
        assert_eq!(limits["heldUsd"], 0.0, "{limits}");
        let artifact = json!({"replay": "cargo test -p rushdino-server --test it spend_cap::resolved_identity:: -- --nocapture", "subscriptionEngine": subscription_engine, "pickedSubscription": picked_subscription, "routed": routed, "workflow": detail, "servedNodes": served_nodes, "reservations": ledger, "trace": trace, "cronRuns": runs, "servedCron": served_cron, "limits": limits});
        let artifact_name =
            format!("resolved_identity_{subscription_engine}_{picked_subscription}_{routed}.json");
        support::server::write_artifact(&artifact_name, &artifact);
        artifact
    }

    #[tokio::test]
    async fn pinned_plan_model_and_reservation_follow_the_profile_despite_later_chat_picks() {
        run_case(false, false, 100.0, false).await;
    }

    #[tokio::test]
    async fn api_key_work_is_denied_when_the_engine_uses_a_subscription() {
        run_case(true, false, 0.0, false).await;
    }

    #[tokio::test]
    async fn subscription_work_runs_when_the_engine_uses_a_capped_api_key() {
        run_case(false, true, 0.0, false).await;
    }

    #[tokio::test]
    async fn jev_routed_plan_model_is_reserved_before_it_executes() {
        run_case(false, false, 100.0, true).await;
    }

    #[tokio::test]
    async fn held_plan_selection_does_not_stall_an_unrelated_plan() {
        let home = tempfile::tempdir().unwrap();
        let calls: Calls = Arc::default();
        let base = serve(
            Router::new()
                .route("/:profile/v1/chat/completions", post(provider))
                .with_state(calls.clone()),
        )
        .await;
        let route = HeldRoute::default();
        let jev_base = serve(
            Router::new()
                .route("/jev", post(held_jev))
                .with_state(route.clone()),
        )
        .await;
        let endpoint = format!("{jev_base}/jev");
        let (api, _server) =
            start_case(home.path(), &base, false, false, 100.0, Some(&endpoint)).await;
        api.turn_with(
            "desktop",
            "draft identity workflow HELD_ROUTE",
            json!({"profile_id": "picked"}),
        )
        .await;
        let held = api.get("/api/workflows").await["items"][0].clone();
        api.turn_with(
            "desktop",
            "draft identity workflow FREE_ROUTE",
            json!({"profile_id": "picked"}),
        )
        .await;
        let free = api.get("/api/workflows").await["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|workflow| workflow["workflowId"] != held["workflowId"])
            .unwrap()
            .clone();
        let held_id = held["workflowId"].as_str().unwrap();
        api.post(&format!("/api/workflows/{held_id}/commands"), json!({"action": "start", "commandId": "held-start", "expectedVersion": held["workflowVersion"]})).await;
        wait_until("the held Jev selection", || async {
            route
                .started
                .load(std::sync::atomic::Ordering::SeqCst)
                .then_some(())
        })
        .await;
        let free_id = free["workflowId"].as_str().unwrap();
        api.post(&format!("/api/workflows/{free_id}/commands"), json!({"action": "start", "commandId": "free-start", "expectedVersion": free["workflowVersion"]})).await;
        let first_free = tokio::time::timeout(
            std::time::Duration::from_millis(1500),
            wait_until("the unrelated Workflow provider call", || async {
                calls
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|call| {
                        call["node"] == true
                            && call["user"]
                                .as_str()
                                .is_some_and(|user| user.contains("FREE_ROUTE"))
                    })
                    .cloned()
            }),
        )
        .await
        .expect("an unrelated Workflow must execute while the first model selection is held");
        assert!(
            !calls.lock().unwrap().iter().any(|call| call["node"] == true
                && call["user"]
                    .as_str()
                    .is_some_and(|user| user.contains("HELD_ROUTE"))),
            "the first selection is no longer held"
        );
        route.release.notify_one();
        let free_result = api.wait_for_workflow(free_id, "completed").await;
        let held_result = api.wait_for_workflow(held_id, "completed").await;
        support::server::write_artifact(
            "workflow_selection_responsiveness.json",
            &json!({"replay": "cargo test -p rushdino-server --test it spend_cap::resolved_identity::held_plan_selection_does_not_stall_an_unrelated_plan -- --nocapture", "firstFreeCallWhileOtherRouteHeld": first_free, "heldPlan": held_result, "freePlan": free_result, "calls": calls.lock().unwrap().clone()}),
        );
    }
}
