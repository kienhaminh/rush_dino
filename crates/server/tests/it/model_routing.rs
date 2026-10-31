//! With `agent.model_selection = "auto"` and a TypeSafe key, Jev picks the model tier and reasoning
//! effort of each chat message; with anything else the default model runs.
//!
//! The server runs as a child process with `TYPESAFE_ENDPOINT` pointed at a mock Jev and an OpenAI
//! profile pointed at a recorded LLM, so the tier is resolved to a real catalog model.
//!
//! Failure modes this guards:
//! - Manual mode asks Jev, or auto mode ignores its answer, so the model never follows the tier;
//! - the tier maps to the wrong model (deep and fast swapped);
//! - Jev down, an unknown tier or effort, or a missing answer picks a guessed model instead of the
//!   default one;
//! - auto mode without a TypeSafe key breaks the run instead of using the default model;
//! - only one of the two chat entry points (the HTTP run the CLI and API use, the WebSocket the app
//!   chats over) routes;
//! - the routing question carries more than the message, or is not a choice question.
//!
//! Workflow nodes no longer call models: script graphs (ADR 0036) replaced the `agent` nodes Jev
//! used to route.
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

type Routed = Arc<Mutex<Vec<Value>>>;

async fn jev(
    State(routed): State<Routed>,
    Json(request): Json<Value>,
) -> (axum::http::StatusCode, Json<Value>) {
    let questions = request["questions"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let query = request["state"]["query"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    if questions.contains_key("model_tier") {
        routed.lock().unwrap().push(request.clone());
        if query.contains("jev-down") {
            return (
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({})),
            );
        }
        let (tier, effort) = if query.contains("deep-please") {
            ("deep", "high")
        } else if query.contains("fast-please") {
            ("fast", "low")
        } else if query.contains("odd-tier") {
            ("enormous", "medium")
        } else if query.contains("odd-effort") {
            ("deep", "ludicrous")
        } else {
            ("balanced", "medium")
        };
        let answers = json!({
            "model_tier": {"type": "choice", "choice": tier},
            "reasoning_effort": {"type": "choice", "choice": effort},
        });
        return (
            axum::http::StatusCode::OK,
            Json(
                json!({"model": "jev-latest", "answers": answers, "usage": {"input_tokens": 5, "output_tokens": 1}}),
            ),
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

async fn start(auto: bool, with_key: bool) -> Instance {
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
    config.security.hmac_auth_enabled = true;
    config.agent.jev = true;
    config.knowledge_graph.enabled = false;
    config.agent.model_selection = if auto {
        rushdino_common::config::ModelSelection::Auto
    } else {
        rushdino_common::config::ModelSelection::Manual
    };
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
    std::fs::write(
        home.path().join("agents").join("software-engineer.md"),
        "---\nname: software-engineer\ndescription: Offline agent\n---\n\nYou are the offline test agent.\n",
    )
    .expect("seed agent");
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

/// Sends `message` as a chat turn, over HTTP or the app's WebSocket, and returns the model and
/// reasoning effort of the request the recorded LLM got for it.
async fn ask(instance: &Instance, message: &str, over_websocket: bool) -> (String, Value) {
    if over_websocket {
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
            request["messages"]
                .as_array()
                .is_some_and(|all| all.iter().any(|m| m["content"] == message))
        })
        .unwrap_or_else(|| panic!("an LLM request for {message:?}"));
    (
        request["model"].as_str().unwrap_or_default().to_owned(),
        request["reasoning_effort"].clone(),
    )
}

#[tokio::test]
async fn jev_picks_the_model_and_effort_of_each_message_in_auto_mode() {
    let manual = start(false, true).await;
    let (model, _) = ask(&manual, "deep-please explain this", false).await;
    assert_eq!(model, DEFAULT_MODEL, "manual mode followed Jev");
    assert!(
        manual.routed.lock().unwrap().is_empty(),
        "manual mode asked Jev"
    );
    manual.server.kill().await;

    let auto = start(true, true).await;
    let mut outcomes = Vec::new();
    for (message, tier_model, effort, over_websocket) in [
        (
            "deep-please plan the migration",
            "gpt-6-astra",
            "high",
            false,
        ),
        ("fast-please say hi", "gpt-6-luna", "low", false),
        ("a plain question", "gpt-6-sol", "medium", false),
        ("deep-please over the socket", "gpt-6-astra", "high", true),
        ("fast-please over the socket", "gpt-6-luna", "low", true),
    ] {
        let (model, sent_effort) = ask(&auto, message, over_websocket).await;
        assert_eq!(model, tier_model, "{message}");
        if !sent_effort.is_null() {
            assert_eq!(sent_effort, effort, "{message}");
        }
        outcomes.push(json!({"message": message, "model": model, "effort": sent_effort}));
    }
    {
        let routed = auto.routed.lock().unwrap();
        assert_eq!(
            routed.len(),
            5,
            "one routing question per message: {routed:?}"
        );
        let question = &routed[0];
        assert_eq!(question["questions"]["model_tier"]["type"], "choice");
        assert_eq!(question["questions"]["reasoning_effort"]["type"], "choice");
        assert_eq!(
            question["state"].as_object().map(|state| state.len()),
            Some(1),
            "the routing question carries only the message: {question}"
        );
    }

    for (message, over_websocket) in [
        ("jev-down please", false),
        ("odd-tier please", false),
        ("odd-effort please", false),
        ("jev-down over the socket", true),
        ("odd-tier over the socket", true),
    ] {
        let (model, _) = ask(&auto, message, over_websocket).await;
        assert_eq!(model, DEFAULT_MODEL, "{message} guessed a model");
        outcomes.push(json!({"message": message, "model": model, "fallback": true}));
    }
    let before_explicit = auto.routed.lock().unwrap().len();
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
    assert_eq!(
        auto.routed.lock().unwrap().len(),
        before_explicit,
        "manual pick was sent to Auto"
    );
    let (status, explicit_auto) = auto
        .server
        .api
        .call(
            Method::POST,
            "/api/chat",
            Some(json!({"message": "fast-please on this provider", "profile_id": "recorded"})),
        )
        .await;
    assert!(status.is_success(), "{explicit_auto}");
    assert_eq!(
        auto.llm.requests.lock().unwrap().last().unwrap()["model"],
        "gpt-6-luna"
    );
    outcomes
        .push(json!({"manualPickInAuto": "gpt-4.1-mini", "explicitProviderAuto": "gpt-6-luna"}));
    auto.server.kill().await;

    let keyless = start(true, false).await;
    let (model, _) = ask(&keyless, "deep-please without a key", false).await;
    let (socket_model, _) = ask(&keyless, "deep-please without a key over the socket", true).await;
    assert_eq!(socket_model, DEFAULT_MODEL);
    assert_eq!(model, DEFAULT_MODEL);
    assert!(keyless.routed.lock().unwrap().is_empty());
    outcomes.push(json!({"message": "no TypeSafe key", "model": model, "fallback": true}));
    keyless.server.kill().await;

    write_artifact("model_routing.json", &json!({"outcomes": outcomes}));
}
