//! Main defaults to fixed selection; opt-in routing freezes one model/effort pair per run.
//!
//! Writes `model_routing.json` to `$CARGO_TARGET_TMPDIR`.
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{extract::State, Json, Router};
use reqwest::Method;
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

use crate::support::{
    server::{start_server_with_env, write_artifact, ServerProcess},
    signed::OwnedServer,
    tool_llm::{serve_llm, Llm},
};

const SECRET: &str = "model-routing-operator-secret";
const DEFAULT_MODEL: &str = "recorded-default";
const MAIN_MODEL: &str = "gpt-6.2-sol";

type Routed = Arc<Mutex<Vec<Value>>>;

async fn jev(
    State(routed): State<Routed>,
    Json(request): Json<Value>,
) -> (axum::http::StatusCode, Json<Value>) {
    let questions = request["questions"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    if questions.contains_key("model_tier") || questions.contains_key("plan") {
        routed.lock().unwrap().push(request);
        return (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": "model routing is retired"})),
        );
    }
    let answers: serde_json::Map<String, Value> = questions
        .keys()
        .map(|key| (key.clone(), json!({"type": "noul", "noul": 0.5})))
        .collect();
    (
        axum::http::StatusCode::OK,
        Json(
            json!({"model": "jev-latest", "answers": answers, "usage": {"input_tokens": 5, "output_tokens": 1}}),
        ),
    )
}

struct Instance {
    server: ServerProcess,
    llm: Llm,
    _llm_server: OwnedServer,
    _jev_server: OwnedServer,
    routed: Routed,
    _home: tempfile::TempDir,
}

async fn start(with_key: bool) -> Instance {
    let home = tempfile::tempdir().expect("temp home");
    let (llm, llm_server) = serve_llm().await;
    let routed = Routed::default();
    let jev_server = OwnedServer::start(
        Router::new()
            .route("/jev", axum::routing::post(jev))
            .with_state(routed.clone()),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("home");
    let mut config =
        AppConfig::load_from_path(&home.path().join("config.toml")).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "recorded".to_owned(),
        name: "recorded".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{}/v1", llm_server.base)),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "recorded".to_owned(),
        model: DEFAULT_MODEL.to_owned(),
    });
    config.agent.jev = true;
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .expect("free port")
        .local_addr()
        .expect("addr")
        .port();
    config.host = "127.0.0.1".to_owned();
    config.port = port;
    config
        .save_to_path(&home.path().join("config.toml"))
        .expect("save config");
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        typesafe_api_key: with_key.then(|| "routing-key".to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "recorded".to_owned(),
        ProfileSecrets {
            api_key: Some("test-key".to_owned()),
            access_token: None,
            refresh_token: None,
            token_expires_at: None,
        },
    );
    credentials
        .save_to_path(&home.path().join("credentials.toml"))
        .expect("save credentials");
    let mut worker = crate::support::bot_template("routing-worker", "Test worker", "You are a worker.");
    worker.tools = Some("read".to_owned());
    worker.model = Some("gpt-4.1".to_owned());
    crate::support::seed_bot_at_home(
        home.path(),
        crate::support::bot_template(
            "software-engineer",
            "Offline agent",
            "You are the offline test agent.",
        ),
    )
    .await;
    crate::support::seed_bot_at_home(home.path(), worker).await;
    let endpoint = format!("{}/jev", jev_server.base);
    let server = start_server_with_env(
        home.path(),
        port,
        SECRET,
        &[("TYPESAFE_ENDPOINT", &endpoint)],
    )
    .await;
    Instance {
        server,
        llm,
        _llm_server: llm_server,
        _jev_server: jev_server,
        routed,
        _home: home,
    }
}

/// Sends `message` through HTTP admission, awaiting run state or delivered updates, and returns the model and
/// reasoning effort of the request the recorded LLM got for it.
async fn ask(instance: &Instance, message: &str, admitted: bool) -> (String, Value) {
    if admitted {
        instance.server.api.turn("desktop", message).await;
    } else {
        let (status, run) = instance
            .server
            .api
            .call(
                Method::POST,
                "/api/runs",
                Some(json!({"message": message, "conversationId": "desktop"})),
            )
            .await;
        assert!(status.is_success(), "{run}");
        let id = run["id"].as_str().expect("run id").to_owned();
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let waited = instance
                .server
                .api
                .get(&format!(
                    "/api/runs/{id}/wait?timeoutMs=200&requireTerminal=true"
                ))
                .await;
            let state = waited["state"].as_str().unwrap_or_default().to_owned();
            if matches!(state.as_str(), "completed" | "failed" | "aborted") {
                assert_eq!(state, "completed", "{waited}");
                break;
            }
            assert!(Instant::now() < deadline, "run {id} stuck in {state}");
        }
    }
    let requests = instance.llm.requests.lock().unwrap();
    let request = requests
        .iter()
        .rev()
        .find(|request| {
            request["messages"].as_array().is_some_and(|all| {
                all.iter().any(|m| {
                    m["content"]
                        .as_str()
                        .is_some_and(|content| content.contains(message))
                })
            })
        })
        .unwrap_or_else(|| panic!("an LLM request for {message:?}"));
    (
        request["model"].as_str().unwrap_or_default().to_owned(),
        request["reasoning_effort"].clone(),
    )
}

#[tokio::test]
async fn main_uses_its_model_without_jev_routing() {
    let auto = start(true).await;
    let mut outcomes = Vec::new();
    for (message, delivered_updates) in [
        ("deep-please plan the migration", false),
        ("fast-please through conversation updates", true),
    ] {
        let (model, effort) = ask(&auto, message, delivered_updates).await;
        assert_eq!(model, MAIN_MODEL, "{message}");
        outcomes.push(json!({"message": message, "model": model, "effort": effort}));
    }
    assert!(
        auto.routed.lock().unwrap().is_empty(),
        "Main asked Jev to route"
    );

    let (status, explicit) = auto.server.api.call(
        Method::POST,
        "/api/chat",
        Some(json!({"message": "deep-please but keep my manual pick", "profile_id": "recorded", "model": "gpt-4.1-mini"})),
    ).await;
    assert!(status.is_success(), "{explicit}");
    assert_eq!(
        auto.llm.requests.lock().unwrap().last().unwrap()["model"],
        "gpt-4.1-mini"
    );
    assert!(
        auto.routed.lock().unwrap().is_empty(),
        "manual pick asked Jev to route"
    );
    let pool = crate::support::server::open_db(auto._home.path()).await;
    for (enabled, message) in [(true, "enabled custom endpoint"), (false, "disabled again")] {
        let (status, body) = auto
            .server
            .api
            .call(
                Method::PATCH,
                "/api/config",
                Some(
                    json!({"agent":{"model_routing":{"enabled":enabled,"profile_id":"recorded"}}}),
                ),
            )
            .await;
        assert!(status.is_success(), "{body}");
        assert_eq!(ask(&auto, message, false).await.0, MAIN_MODEL);
        let decision: Option<String> = sqlx::query_scalar("SELECT s.decision_json FROM run_model_selections s JOIN runtime_runs r ON r.id=s.run_id WHERE r.input_text=?")
            .bind(message).fetch_optional(&pool).await.unwrap();
        if enabled {
            assert_eq!(
                serde_json::from_str::<Value>(&decision.unwrap()).unwrap()["reason"],
                "unsupported_connection"
            );
        } else {
            assert!(decision.is_none(), "off still admitted routing");
        }
    }
    pool.close().await;
    assert!(
        auto.routed.lock().unwrap().is_empty(),
        "custom endpoints must not invoke routing"
    );
    auto.server.kill().await;

    let keyless = start(false).await;
    let (model, _) = ask(&keyless, "deep-please without a key", false).await;
    assert_eq!(model, MAIN_MODEL);
    assert!(keyless.routed.lock().unwrap().is_empty());
    keyless.server.kill().await;
    outcomes.push(json!({"message": "no TypeSafe key", "model": model}));
    write_artifact("model_routing.json", &json!({"outcomes": outcomes}));
}

#[tokio::test]
async fn assignments_select_worker_model_and_trace_while_ordinary_inbox_keeps_agent_model() {
    let instance = start(true).await;
    let pool = sqlx::SqlitePool::connect(&format!(
        "sqlite://{}",
        instance._home.path().join("data.db").display()
    ))
    .await
    .expect("open database");
    let mut evidence = Vec::new();
    for (message, tier, expected) in [
        ("assignment fast default", None, MAIN_MODEL),
        ("assignment balanced explicit", Some("balanced"), MAIN_MODEL),
        ("ordinary inbox message", None, "gpt-4.1"),
    ] {
        if message.starts_with("assignment") {
            let (status, assigned) = instance
                .server
                .api
                .call(
                    Method::POST,
                    "/api/agents/routing-worker/assign",
                    Some(json!({"message": message, "modelTier": tier})),
                )
                .await;
            assert!(status.is_success(), "{assigned}");
            let stored_tier: Option<String> =
                sqlx::query_scalar("SELECT assignment_tier FROM agent_messages WHERE id=?")
                    .bind(assigned["assignmentId"].as_str().expect("assignment id"))
                    .fetch_one(&pool)
                    .await
                    .expect("stored assignment tier");
            assert_eq!(stored_tier.as_deref(), Some(tier.unwrap_or("fast")));
        } else {
            let (status, sent) = instance.server.api.call(Method::POST, "/api/agent-tools/inbox", Some(json!({"args": {"action": "send", "to": "routing-worker", "content": message}}))).await;
            assert!(status.is_success(), "{sent}");
        }
        let deadline = Instant::now() + Duration::from_secs(30);
        let (model, trace_model) = loop {
            let model = instance
                .llm
                .requests
                .lock()
                .unwrap()
                .iter()
                .find(|request| {
                    request["messages"].as_array().is_some_and(|messages| {
                        messages
                            .iter()
                            .any(|item| crate::support::text_of(item).contains(message))
                    })
                })
                .map(|request| request["model"].clone());
            let trace_model: Option<String> = sqlx::query_scalar::<_, Option<String>>(
                "SELECT model FROM trace_spans WHERE name = 'inbox: routing-worker' AND input_excerpt = ? AND status = 'ok'"
            ).bind(message).fetch_optional(&pool).await.expect("query worker trace").flatten();
            if let (Some(model), Some(trace_model)) = (model, trace_model) {
                break (model, trace_model);
            }
            assert!(
                Instant::now() < deadline,
                "worker or trace did not finish for {message}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert_eq!(model, expected, "provider model for {message}");
        if message.starts_with("assignment") {
            assert_eq!(trace_model, expected, "trace model for {message}");
        }
        evidence.push(json!({"message": message, "model": model, "traceModel": trace_model}));
    }
    assert!(
        instance.routed.lock().unwrap().is_empty(),
        "worker asked Jev to route"
    );
    write_artifact(
        "assignment_model_routing.json",
        &json!({"outcomes": evidence}),
    );
    pool.close().await;
    instance.server.kill().await;
}

mod opt_in {
    use super::*;
    use rushdino_agent::{engine::AssistantRunOverrides, model_routing::RoutingPolicy};
    use rushdino_common::{
        config::{ModelRoutingCandidate, ModelRoutingConfig},
        jev::JevClient,
    };

    /// The routing fixture's own baseline profile model, distinct from Main's harness default.
    const BASELINE_MODEL: &str = "gpt-6.1-terra";
    use rushdino_providers::{
        types::{OpenAIAuth, ProviderConfig, ThinkingLevel},
        ProviderService,
    };
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::sync::Notify;

    #[derive(Clone, Default)]
    struct Wire {
        chat: Routed,
        decisions: Routed,
        hold_chat: Arc<AtomicBool>,
        chat_started: Arc<Notify>,
        release_chat: Arc<Notify>,
        decision_started: Arc<Notify>,
    }

    async fn chat(State(wire): State<Wire>, Json(body): Json<Value>) -> String {
        wire.chat.lock().unwrap().push(body);
        if wire.hold_chat.swap(false, Ordering::SeqCst) {
            wire.chat_started.notify_one();
            wire.release_chat.notified().await;
        }
        let chunk = json!({"choices":[{"index":0,"delta":{"content":"finished-prior-work"},"finish_reason":"stop"}],"usage":{"prompt_tokens":12,"completion_tokens":2}});
        format!("data: {chunk}\n\ndata: [DONE]\n\n")
    }

    async fn decide(
        State(wire): State<Wire>,
        Json(body): Json<Value>,
    ) -> (axum::http::StatusCode, Json<Value>) {
        wire.decisions.lock().unwrap().push(body.clone());
        wire.decision_started.notify_one();
        let task = body["state"]["request"].as_str().unwrap();
        if task == "slow" || task == "abort" {
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        if task == "rate-limit" {
            return (axum::http::StatusCode::TOO_MANY_REQUESTS, Json(json!({})));
        }
        if task == "malformed" {
            return (axum::http::StatusCode::OK, Json(json!({"answers":{}})));
        }
        let selected = if body["questions"]["plan"]["criteria"].get("p1").is_some() {
            "p1"
        } else {
            "p0"
        };
        let distribution: serde_json::Map<String, Value> = body["questions"]["plan"]["criteria"]
            .as_object()
            .unwrap()
            .keys()
            .map(|key| (key.clone(), json!(if key == selected { 1.0 } else { 0.0 })))
            .collect();
        (
            axum::http::StatusCode::OK,
            Json(json!({"model":"jev-offline", "answers":{
            "plan":{"type":"choice","choice":selected,"probabilities":distribution},
            "sufficient":{"type":"noul","noul":if task == "uncertain" {0.6} else {0.95}}
        }, "usage":{"input_tokens":30,"output_tokens":10}})),
        )
    }

    fn overrides(effort: Option<ThinkingLevel>) -> AssistantRunOverrides {
        // The connection policy is validated against an official profile. Only its
        // inference transport is replaced by loopback in this fixture; no live calls.
        let official = ProviderService::from_config(&ProviderConfig::OpenAI {
            auth: OpenAIAuth::ApiKey {
                api_key: "offline-key".into(),
            },
            model: BASELINE_MODEL.into(),
            base_url: None,
        })
        .unwrap();
        let config = ModelRoutingConfig {
            enabled: true,
            profile_id: "recorded".into(),
            candidates: vec![
                ModelRoutingCandidate {
                    model: BASELINE_MODEL.into(),
                    effort: "low".into(),
                    description: "Legacy pair excluded by the routing floor".into(),
                },
                ModelRoutingCandidate {
                    model: BASELINE_MODEL.into(),
                    effort: "medium".into(),
                    description: "Simple bounded work".into(),
                },
                ModelRoutingCandidate {
                    model: "gpt-6.1-sol".into(),
                    effort: "high".into(),
                    description: "Difficult multi-step work".into(),
                },
            ],
        };
        AssistantRunOverrides {
            model_routing: RoutingPolicy::new(&config, &official, "recorded", effort.clone()),
            profile_id: Some("recorded".into()),
            thinking_level: effort,
            ..Default::default()
        }
    }

    struct Fixture {
        state: rushdino_server::AppState,
        wire: Wire,
        _server: OwnedServer,
        _home: tempfile::TempDir,
    }

    async fn start() -> Fixture {
        let home = tempfile::tempdir().unwrap();
        let wire = Wire::default();
        let server = OwnedServer::start(
            crate::support::responses_mock::routes(axum::routing::post(chat))
                .route("/jev", axum::routing::post(decide))
                .with_state(wire.clone()),
        )
        .await;
        let mut config = AppConfig {
            profiles: vec![ProviderProfile {
                id: "recorded".into(),
                name: "Recorded".into(),
                provider_kind: Provider::OpenAI,
                auth_method: AuthMethod::ApiKey,
                base_url: Some(format!("{}/v1", server.base)),
            }],
            chat_model_choice: Some(crate::support::chat_on("recorded", BASELINE_MODEL)),
            ..Default::default()
        };
        config.agent.jev = false;
        config.agent.thinking_level = Some("medium".into());
        let mut credentials = CredentialsConfig {
            typesafe_api_key: Some("routing-fixture-secret".into()),
            ..Default::default()
        };
        credentials.profiles.insert(
            "recorded".into(),
            ProfileSecrets {
                api_key: Some("offline-key".into()),
                ..Default::default()
            },
        );
        let (_, state) =
            crate::support::build_test_app_with_state(home.path(), config, credentials).await;
        state
            .set_jev_for_tests(
                JevClient::with_endpoint("routing-fixture-secret", format!("{}/jev", server.base))
                    .unwrap(),
            )
            .await
            .unwrap();
        state
            .engine()
            .unwrap()
            .ensure_app_conversations()
            .await
            .unwrap();
        Fixture {
            state,
            wire,
            _server: server,
            _home: home,
        }
    }

    async fn decision(f: &Fixture, run: &str) -> Value {
        let raw: String =
            sqlx::query_scalar("SELECT decision_json FROM run_model_selections WHERE run_id=?")
                .bind(run)
                .fetch_one(f.state.pool().as_ref())
                .await
                .unwrap();
        serde_json::from_str(&raw).unwrap()
    }

    #[tokio::test]
    async fn routed_pair_reaches_the_wire_and_fallbacks_keep_the_baseline() {
        let f = start().await;
        let engine = f.state.engine().unwrap();
        let mut outcomes = vec![];
        let oversized = "large ".repeat(1500);
        for (task, effort, expected_model, expected_effort, reason) in [
            ("complex", None, "gpt-6.1-sol", "high", "selected"),
            (
                "pinned medium",
                Some(ThinkingLevel::Medium),
                BASELINE_MODEL,
                "medium",
                "selected",
            ),
            (
                "pinned low",
                Some(ThinkingLevel::Low),
                BASELINE_MODEL,
                "low",
                "no_eligible_pair",
            ),
            (
                "uncertain",
                None,
                BASELINE_MODEL,
                "medium",
                "insufficient_context",
            ),
            ("malformed", None, BASELINE_MODEL, "medium", "invalid_response"),
            (
                "rate-limit",
                None,
                BASELINE_MODEL,
                "medium",
                "decision_unavailable",
            ),
            ("slow", None, BASELINE_MODEL, "medium", "timeout"),
            (
                oversized.as_str(),
                None,
                BASELINE_MODEL,
                "medium",
                "request_too_large",
            ),
            (
                "routing-fixture-secret",
                None,
                BASELINE_MODEL,
                "medium",
                "sensitive_context",
            ),
        ] {
            // Keep each case independent of secret/context residue from the previous one.
            engine.reset_session("desktop").await.unwrap();
            let (run, done) = engine
                .submit_http_run_with_overrides("desktop", "desktop", task, overrides(effort))
                .await
                .unwrap();
            done.await.unwrap().unwrap();
            let saved = decision(&f, &run.id).await;
            assert_eq!(saved["reason"], reason, "{saved}");
            let request = f.wire.chat.lock().unwrap().last().unwrap().clone();
            assert_eq!(request["model"], expected_model, "{saved}");
            assert_eq!(request["reasoning_effort"], expected_effort, "{saved}");
            assert_eq!(engine.get_run(&run.id).await.unwrap().model, expected_model);
            outcomes.push(json!({"task":if reason=="sensitive_context" {"secret control"} else {task},"decision":saved,"wire_model":request["model"],"wire_effort":request["reasoning_effort"]}));
        }
        {
            let decisions = f.wire.decisions.lock().unwrap();
            assert!(!decisions
                .iter()
                .any(|v| v.to_string().contains("routing-fixture-secret")));
            assert_eq!(
                decisions
                    .iter()
                    .filter(|v| v["state"]["request"] == "rate-limit")
                    .count(),
                1,
                "deadline-bound routing must not retry"
            );
        }
        write_artifact("model_effort_routing.json", &json!({"outcomes":outcomes}));
        engine.reset_session("desktop").await.unwrap();
        sqlx::query("CREATE TRIGGER reject_model_selection BEFORE UPDATE OF decision_json ON run_model_selections BEGIN SELECT RAISE(ABORT, 'fixture write failure'); END")
            .execute(f.state.pool().as_ref()).await.unwrap();
        let before = f.wire.chat.lock().unwrap().len();
        let (run, done) = engine
            .submit_http_run_with_overrides("desktop", "desktop", "complex", overrides(None))
            .await
            .unwrap();
        assert!(done.await.unwrap().is_err());
        assert_eq!(
            engine.get_run(&run.id).await.unwrap().state,
            rushdino_agent::RunState::Failed
        );
        assert_eq!(
            f.wire.chat.lock().unwrap().len(),
            before,
            "an unpersisted plan must not execute"
        );
        engine.stop_background_work().await;
    }

    #[tokio::test]
    async fn queued_routing_sees_completed_context_and_abort_cannot_apply_a_late_choice() {
        let f = start().await;
        let engine = f.state.engine().unwrap();
        f.wire.hold_chat.store(true, Ordering::SeqCst);
        let (_, first) = engine
            .submit_http_run_with_overrides(
                "desktop",
                "desktop",
                "prior task",
                AssistantRunOverrides::default(),
            )
            .await
            .unwrap();
        f.wire.chat_started.notified().await;
        let (queued, second) = engine
            .submit_http_run_with_overrides("desktop", "desktop", "uncertain", overrides(None))
            .await
            .unwrap();
        assert_eq!(queued.state, rushdino_agent::RunState::Queued);
        *f.state.runtime.thinking_level_override.write().unwrap() = Some(ThinkingLevel::Xhigh);
        f.wire.release_chat.notify_one();
        first.await.unwrap().unwrap();
        second.await.unwrap().unwrap();
        let saved = decision(&f, &queued.id).await;
        assert_eq!(
            saved["applied"]["effort"], "medium",
            "baseline must freeze at admission"
        );
        assert!(saved["evidence"]["state"]["recent_context"]
            .to_string()
            .contains("finished-prior-work"));
        let before_system = f.wire.chat.lock().unwrap().last().unwrap()["messages"][0]["content"]
            .as_str()
            .unwrap()
            .to_owned();
        let (run, routed) = engine
            .submit_http_run_with_overrides("desktop", "desktop", "complex", overrides(None))
            .await
            .unwrap();
        routed.await.unwrap().unwrap();
        assert_eq!(
            decision(&f, &run.id).await["applied"]["model"],
            "gpt-6.1-sol"
        );
        let after_system = f.wire.chat.lock().unwrap().last().unwrap()["messages"][0]["content"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(
            before_system, after_system,
            "automatic switching must keep the system prompt byte-identical"
        );
        assert!(f.wire.chat.lock().unwrap().last().unwrap()["messages"]
            .to_string()
            .contains("prior task"));
        // Drain notification permits from previous decisions before waiting on this request.
        let notified = f.wire.decision_started.notified();
        tokio::pin!(notified);
        let _ = tokio::time::timeout(Duration::from_millis(1), &mut notified).await;
        let before = f.wire.chat.lock().unwrap().len();
        let (run, done) = engine
            .submit_http_run_with_overrides("desktop", "desktop", "abort", overrides(None))
            .await
            .unwrap();
        f.wire.decision_started.notified().await;
        engine.abort_run(&run.id).await.unwrap();
        assert!(done.await.unwrap().is_err());
        let saved: Option<String> =
            sqlx::query_scalar("SELECT decision_json FROM run_model_selections WHERE run_id=?")
                .bind(&run.id)
                .fetch_one(f.state.pool().as_ref())
                .await
                .unwrap();
        assert!(saved.is_none(), "aborted selection was applied");
        assert_eq!(f.wire.chat.lock().unwrap().len(), before);
        engine.stop_background_work().await;
    }
}
