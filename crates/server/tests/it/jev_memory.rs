use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use axum::{
    body::{to_bytes, Body},
    extract::State,
    http::{Method, Request, StatusCode},
    routing::post,
    Json, Router,
};
use rushdino_agent::memory::MemoryManager;
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    jev::JevClient,
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tower::util::ServiceExt;

use crate::support;

type CapturedRequests = Arc<Mutex<Vec<Value>>>;

async fn mock_completions(
    State(captured): State<CapturedRequests>,
    Json(body): Json<Value>,
) -> String {
    captured.lock().expect("captured requests").push(body);
    let chunk = json!({
        "id": "jev-memory-test",
        "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": "Understood."}, "finish_reason": "stop"}]
    });
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

async fn judge(
    State(expected_key): State<Arc<String>>,
    headers: axum::http::HeaderMap,
    Json(request): Json<Value>,
) -> Json<Value> {
    assert_eq!(
        headers
            .get("authorization")
            .and_then(|value| value.to_str().ok()),
        Some(format!("Bearer {expected_key}").as_str())
    );
    assert_eq!(request["model"], "jev-latest");
    if request["questions"]["durable"].is_object() {
        assert_eq!(request["questions"]["durable"]["type"], "noul");
        return Json(json!({
            "model": "jev-latest",
            "answers": {"durable": {"type": "noul", "noul": 0.04}},
            "usage": {"input_tokens": 10, "output_tokens": 1}
        }));
    }
    let candidates = request["state"]["candidates"]
        .as_array()
        .expect("candidate array");
    if candidates.iter().any(|candidate| candidate == "MALFORMED") {
        return Json(
            json!({"model": "jev-latest", "answers": {}, "usage": {"input_tokens": 1, "output_tokens": 1}}),
        );
    }
    // The stub's choice is scripted: it picks memory/fact candidates mentioning
    // `CHOSEN_MARKER`.
    // Whether Jev judges relevance well belongs in real-model evals.
    let questions = request["questions"].as_object().expect("questions");
    let mut answers = serde_json::Map::new();
    for (index, _) in candidates.iter().enumerate() {
        let key = format!("candidate_{index}");
        assert_eq!(questions[&key]["type"], "noul");
        let candidate = candidates[index].as_str().expect("candidate text");
        let chosen = candidate.contains(CHOSEN_MARKER);
        let probability = if chosen { 0.94 } else { 0.06 };
        answers.insert(key, json!({"type": "noul", "noul": probability}));
    }
    Json(
        json!({"model": "jev-latest", "answers": answers, "usage": {"input_tokens": 10, "output_tokens": 2}}),
    )
}

/// Text the Jev stub picks out of memory and fact candidates.
const CHOSEN_MARKER: &str = "Neovim";

#[tokio::test]
async fn memory_candidates_reach_jev_and_its_chosen_ones_are_returned() {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind Jev stub");
    let endpoint = format!(
        "http://{}/v1/systemone",
        listener.local_addr().expect("address")
    );
    let app = Router::new()
        .route("/v1/systemone", post(judge))
        .with_state(Arc::new("jev-test-key".to_owned()));
    let server =
        tokio::spawn(async move { axum::serve(listener, app).await.expect("serve Jev stub") });

    let home = tempfile::tempdir().expect("temp home");
    std::fs::create_dir_all(home.path().join("memory/daily")).expect("memory dir");
    std::fs::write(
        home.path().join("MEMORY.md"),
        "The user prefers Neovim for editing.\n\nThe user likes green tea.",
    )
    .expect("memory file");
    std::fs::write(
        home.path().join("memory/daily/2024-02-29.md"),
        "A meeting was rescheduled.",
    )
    .expect("daily file");

    let jev = JevClient::with_endpoint("jev-test-key", endpoint).expect("Jev client");
    let memory = MemoryManager::new(home.path().to_owned());
    let selected = memory
        .select_relevant(&jev, "Which editor does the user prefer?", 4)
        .await
        .expect("selected memory");

    assert_eq!(selected.len(), 1);
    assert!(selected[0].content.contains(CHOSEN_MARKER));
    assert_eq!(selected[0].path, "MEMORY.md");
    assert!(
        jev.rank("test", &["MALFORMED".to_owned()]).await.is_err(),
        "a Jev answer missing candidate keys must be an error"
    );

    std::fs::write(home.path().join("MEMORY.md"), "The user likes green tea.")
        .expect("replace main memory");
    std::fs::write(
        home.path().join("memory/daily/2020-01-01.md"),
        "The user's preferred editor is Neovim.",
    )
    .expect("old relevant note");
    for day in 1..=31 {
        std::fs::write(
            home.path()
                .join(format!("memory/daily/2026-10-{day:02}.md")),
            "A routine meeting was scheduled.",
        )
        .expect("newer note");
    }
    let old_note = memory
        .select_relevant(&jev, "Which editor does the user prefer?", 4)
        .await
        .expect("old note selection");
    assert_eq!(
        old_note.len(),
        1,
        "an old daily note must still reach Jev behind 31 newer ones"
    );
    assert_eq!(old_note[0].path, "memory/daily/2020-01-01.md");

    server.abort();
}

#[tokio::test]
async fn typesafe_credential_is_persisted_and_redacted() {
    let home = tempfile::tempdir().expect("temp home");
    let profile = ProviderProfile {
        id: "offline-openai".to_owned(),
        name: "Offline OpenAI".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some("http://127.0.0.1:9/v1".to_owned()),
    };
    let app = support::create_test_app(home.path(), vec![profile], "fixture-model").await;

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PATCH)
                .uri("/api/credentials")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"typesafe_api_key": "test-secret"}).to_string(),
                ))
                .expect("credential request"),
        )
        .await
        .expect("credential response");
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("credential body");
    let masked: Value = serde_json::from_slice(&body).expect("masked credentials");
    assert_eq!(masked["typesafe_api_key"], "***");

    let stored =
        rushdino_common::CredentialsConfig::load_from_path(&home.path().join("credentials.toml"))
            .expect("stored credentials");
    assert_eq!(stored.typesafe_api_key.as_deref(), Some("test-secret"));
}

#[tokio::test]
async fn selected_memory_reaches_openai_compatible_provider_system_prompt() {
    let jev_listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind Jev stub");
    let jev_endpoint = format!(
        "http://{}/v1/systemone",
        jev_listener.local_addr().expect("Jev address")
    );
    let jev_app = Router::new()
        .route("/v1/systemone", post(judge))
        .with_state(Arc::new("jev-test-key".to_owned()));
    let jev_server = tokio::spawn(async move {
        axum::serve(jev_listener, jev_app)
            .await
            .expect("serve Jev stub")
    });

    let provider_listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind provider stub");
    let provider_url = format!(
        "http://{}",
        provider_listener.local_addr().expect("provider address")
    );
    let captured: CapturedRequests = Arc::default();
    let provider_app = Router::new()
        .merge(crate::support::responses_mock::routes(post(
            mock_completions,
        )))
        .with_state(captured.clone());
    let provider_server = tokio::spawn(async move {
        axum::serve(provider_listener, provider_app)
            .await
            .expect("serve provider stub")
    });

    let home = tempfile::tempdir().expect("temp home");
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("initialize home");
    std::fs::write(
        home.path().join("MEMORY.md"),
        "The user prefers Neovim for editing.",
    )
    .expect("memory file");
    let profile = ProviderProfile {
        id: "memory-mock".to_owned(),
        name: "OpenAI test mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{provider_url}/v1")),
    };
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .expect("free port")
        .local_addr()
        .expect("app address")
        .port();
    let mut config = AppConfig {
        host: "127.0.0.1".to_owned(),
        port,
        profiles: vec![profile],
        chat_model_choice: Some(support::chat_on("memory-mock", "gpt-6.1-terra")),
        agent: rushdino_common::config::AgentSection {
            jev: true,
            acknowledge_tool_work: false,
            ..Default::default()
        },
        ..AppConfig::load_from_path(&home.path().join("config.toml")).expect("load config")
    };
    config.dreaming.scheduled = false;
    config
        .save_to_path(&home.path().join("config.toml"))
        .expect("save config");
    let secret = "jev-memory-test-secret";
    let mut credentials = CredentialsConfig {
        api_secret: Some(secret.to_owned()),
        typesafe_api_key: Some("jev-test-key".to_owned()),
        ..CredentialsConfig::default()
    };
    credentials.profiles.insert(
        "memory-mock".to_owned(),
        ProfileSecrets {
            api_key: Some("test-key".to_owned()),
            ..Default::default()
        },
    );
    credentials
        .save_to_path(&home.path().join("credentials.toml"))
        .expect("save credentials");
    let app_server = support::server::start_server_with_env(
        home.path(),
        port,
        secret,
        &[("TYPESAFE_ENDPOINT", &jev_endpoint)],
    )
    .await;

    app_server
        .api
        .post(
            "/api/runs",
            json!({"message": "Which editor does the user prefer?"}),
        )
        .await;
    let provider_request = support::server::wait_until("provider request", || async {
        captured.lock().expect("captured requests").first().cloned()
    })
    .await;
    assert!(matches!(
        provider_request["messages"][0]["role"].as_str(),
        Some("system" | "developer")
    ));
    let all_content: Vec<&str> = provider_request["messages"]
        .as_array()
        .expect("provider messages")
        .iter()
        .map(|message| message["content"].as_str().unwrap_or_default())
        .collect();
    assert!(
        all_content.iter().any(|content| content.contains("Neovim")),
        "selected memory must reach the provider request"
    );
    let artifact = json!({
        "provider_first_role": provider_request["messages"][0]["role"],
        "selected_memory_in_provider_request": all_content.iter().any(|content| content.contains("Neovim")),
        "system_message_count": provider_request["messages"]
            .as_array()
            .expect("provider messages")
            .iter()
            .filter(|message| matches!(message["role"].as_str(), Some("system" | "developer")))
            .count()
    });
    let artifact_path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("jev_memory_selection.json");
    std::fs::write(
        &artifact_path,
        serde_json::to_string_pretty(&artifact).expect("serialize Jev artifact"),
    )
    .expect("write Jev artifact");

    app_server.kill().await;
    provider_server.abort();
    jev_server.abort();
}
