//! Main uses its fixed model without asking Jev to route, including Project requests that
//! persist an automatic profile choice for later execution. Explicit choices remain honored.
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
const MAIN_MODEL: &str = "gpt-6.1-terra";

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
    std::fs::write(
        home.path().join("agents").join("routing-worker.md"),
        "---\nname: routing-worker\ndescription: Test worker\ntools: read\ninbox_enabled: true\nmodel: gpt-4.1\n---\n\nYou are a worker.\n",
    ).expect("seed routing worker");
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
    let auto = start(true, true).await;
    let mut outcomes = Vec::new();
    for (message, socket) in [
        ("deep-please plan the migration", false),
        ("fast-please over the socket", true),
    ] {
        let (model, effort) = ask(&auto, message, socket).await;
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

    let keyless = start(true, false).await;
    let (model, _) = ask(&keyless, "deep-please without a key", false).await;
    assert_eq!(model, MAIN_MODEL);
    assert!(keyless.routed.lock().unwrap().is_empty());
    keyless.server.kill().await;
    outcomes.push(json!({"message": "no TypeSafe key", "model": model}));
    write_artifact("model_routing.json", &json!({"outcomes": outcomes}));
}

#[tokio::test]
async fn queued_project_main_keeps_its_auto_profile_model_without_jev_routing() {
    let instance = start(true, true).await;
    let (status, project) = instance
        .server
        .api
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({"name": "Routing project"})),
        )
        .await;
    assert!(status.is_success(), "{project}");
    let project_id = project["id"].as_str().expect("project id");
    let message = "fast-please project routing regression";
    let (status, run) = instance
        .server
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({
                "message": message, "conversationId": "desktop", "projectId": project_id,
                "profileId": "recorded"
            })),
        )
        .await;
    assert!(status.is_success(), "{run}");
    let id = run["id"].as_str().expect("run id");
    let pool = sqlx::SqlitePool::connect(&format!(
        "sqlite://{}",
        instance._home.path().join("data.db").display()
    ))
    .await
    .expect("open database");
    let (model, selection): (String, String) = sqlx::query_as(
        "SELECT r.model,q.model_selection FROM runtime_runs r JOIN project_requests q ON q.run_id=r.id WHERE r.id=?"
    ).bind(id).fetch_one(&pool).await.expect("queued Project model choice");
    assert_eq!(selection, "auto");
    assert_eq!(model, DEFAULT_MODEL);
    let completed = instance
        .server
        .api
        .get(&format!(
            "/api/runs/{id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(completed["state"], "completed", "{completed}");
    {
        let requests = instance.llm.requests.lock().unwrap();
        let request = requests
            .iter()
            .find(|request| {
                request["messages"].as_array().is_some_and(|messages| {
                    messages.iter().any(|item| {
                        item["content"]
                            .as_str()
                            .is_some_and(|content| content.contains(message))
                    })
                })
            })
            .expect("Project Main provider request");
        assert_eq!(request["model"], model);
    }
    assert!(
        instance.routed.lock().unwrap().is_empty(),
        "Project Main asked Jev to route"
    );
    pool.close().await;
    instance.server.kill().await;
}

#[tokio::test]
async fn assignments_select_worker_model_and_trace_while_ordinary_inbox_keeps_agent_model() {
    let instance = start(true, true).await;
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
