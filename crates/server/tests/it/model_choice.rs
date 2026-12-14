//! Main and assigned workers run on their configured model; no step asks Jev to pick a model
//! or effort per turn, and a manual pick reaches the wire unchanged.
//!
//! Writes `model_choice.json` and `assignment_model_choice.json` to `$CARGO_TARGET_TMPDIR`.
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

const SECRET: &str = "model-choice-operator-secret";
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
        auth_method: AuthMethod::OAuth,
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
            api_key: None,
            access_token: Some("test-key".to_owned()),
            refresh_token: None,
            token_expires_at: None,
        },
    );
    credentials
        .save_to_path(&home.path().join("credentials.toml"))
        .expect("save credentials");
    let mut worker =
        crate::support::bot_template("routing-worker", "Test worker", "You are a worker.");
    worker.tools = Some("read".to_owned());
    worker.profile_id = Some("recorded".to_owned());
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
    auto.server.kill().await;

    let keyless = start(false).await;
    let (model, _) = ask(&keyless, "deep-please without a key", false).await;
    assert_eq!(model, MAIN_MODEL);
    assert!(keyless.routed.lock().unwrap().is_empty());
    keyless.server.kill().await;
    outcomes.push(json!({"message": "no TypeSafe key", "model": model}));
    write_artifact("model_choice.json", &json!({"outcomes": outcomes}));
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
    let worker_id: String = sqlx::query_scalar("SELECT id FROM bots WHERE slug = 'routing-worker'")
        .fetch_one(&pool)
        .await
        .expect("worker UUID");
    let mut evidence = Vec::new();
    for (message, tier, expected) in [
        // A worker with no tier runs in normal mode, on its own model.
        ("assignment without a tier", None, "gpt-4.1"),
        ("ordinary inbox message", None, "gpt-4.1"),
    ] {
        if message.starts_with("assignment") {
            let (status, assigned) = instance
                .server
                .api
                .call(
                    Method::POST,
                    "/api/agents/routing-worker/assign",
                    Some(json!({"message": message})),
                )
                .await;
            assert!(status.is_success(), "{assigned}");
            let stored_tier: Option<String> =
                sqlx::query_scalar("SELECT assignment_tier FROM agent_messages WHERE id=?")
                    .bind(assigned["assignmentId"].as_str().expect("assignment id"))
                    .fetch_one(&pool)
                    .await
                    .expect("stored assignment tier");
            assert_eq!(stored_tier.as_deref(), tier);
        } else {
            let msg = json!({
                "tool": "message_agent",
                "args": {"to": "routing-worker", "content": message}
            })
            .to_string();
            let (status, sent) = instance
                .server
                .api
                .call(
                    Method::POST,
                    "/api/runs",
                    Some(json!({"conversationId": "desktop", "message": msg})),
                )
                .await;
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
                            .any(|item| crate::support::text_of(item).contains("You are a worker."))
                            && messages
                                .iter()
                                .any(|item| crate::support::text_of(item).contains(message))
                    })
                })
                .map(|request| request["model"].clone());
            let trace_model: Option<String> = sqlx::query_scalar::<_, Option<String>>(
                "SELECT model FROM trace_spans WHERE name = 'inbox: routing-worker' AND agent_id = ? AND input_excerpt = ? AND status = 'ok'"
            ).bind(&worker_id).bind(message).fetch_optional(&pool).await.expect("query worker trace").flatten();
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
        "assignment_model_choice.json",
        &json!({"outcomes": evidence}),
    );
    pool.close().await;
    instance.server.kill().await;
}
