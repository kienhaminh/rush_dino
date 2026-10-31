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
    config::{AuthMethod, KnowledgeGraphConfig, Provider, ProviderProfile},
    jev::JevClient,
    AppConfig, CredentialsConfig,
};
use rushdino_knowledge_graph::KnowledgeGraphService;
use rushdino_providers::{types::ProviderConfig, ProviderService};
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
    // The stub's choice is scripted: it picks tool candidates named
    // `memory_search` and memory/fact candidates mentioning `CHOSEN_MARKER`.
    // Whether Jev judges relevance well belongs in real-model evals.
    let questions = request["questions"].as_object().expect("questions");
    let mut answers = serde_json::Map::new();
    for (index, _) in candidates.iter().enumerate() {
        let key = format!("candidate_{index}");
        assert_eq!(questions[&key]["type"], "noul");
        let candidate = candidates[index].as_str().expect("candidate text");
        let selecting_tools = questions[&key]["instructions"]
            .as_str()
            .is_some_and(|text| text.starts_with("Is the tool"));
        let chosen = if selecting_tools {
            candidate.starts_with("memory_search:")
        } else {
            candidate.contains(CHOSEN_MARKER)
        };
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
async fn memory_and_fact_candidates_reach_jev_and_its_chosen_ones_are_returned() {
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

    let pool = rushdino_common::db::init_pool(&home.path().join("data.db"))
        .await
        .expect("graph database");
    rushdino_common::db::run_migrations(&pool)
        .await
        .expect("graph schema");
    sqlx::query("INSERT INTO kg_entities (id, canonical_name, normalized_name, first_seen_at, last_seen_at) VALUES ('user', 'User', 'user', '2024-02-29', '2024-02-29'), ('editor', 'Neovim', 'neovim', '2024-02-29', '2024-02-29'), ('drink', 'Green tea', 'green tea', '2024-02-29', '2024-02-29')")
        .execute(&pool)
        .await
        .expect("graph entities");
    sqlx::query("INSERT INTO kg_relations (id, subject_entity_id, predicate, object_entity_id, confidence, support_count, first_seen_at, last_seen_at) VALUES ('editor-fact', 'user', 'prefers_editor', 'editor', 0.8, 1, '2024-02-29', '2024-02-29'), ('drink-fact', 'user', 'prefers_drink', 'drink', 0.9, 1, '2024-02-29', '2024-02-29')")
        .execute(&pool)
        .await
        .expect("graph facts");
    for index in 0..65 {
        let entity_id = format!("distractor-entity-{index}");
        let relation_id = format!("distractor-fact-{index}");
        sqlx::query("INSERT INTO kg_entities (id, canonical_name, normalized_name, first_seen_at, last_seen_at) VALUES (?1, ?2, ?3, '2026-09-26', '2026-09-26')")
            .bind(&entity_id)
            .bind(format!("Drink {index}"))
            .bind(format!("drink {index}"))
            .execute(&pool)
            .await
            .expect("distractor entity");
        sqlx::query("INSERT INTO kg_relations (id, subject_entity_id, predicate, object_entity_id, confidence, support_count, first_seen_at, last_seen_at) VALUES (?1, 'user', 'likes_drink', ?2, 0.99, 100, '2026-09-26', '2026-09-26')")
            .bind(relation_id)
            .bind(entity_id)
            .execute(&pool)
            .await
            .expect("distractor fact");
    }
    let provider = ProviderService::from_config(&ProviderConfig::Ollama {
        base_url: "http://127.0.0.1:1".to_owned(),
        model: "unused".to_owned(),
        api_key: None,
    })
    .expect("provider fixture");
    let graph = KnowledgeGraphService::new(
        pool,
        Arc::new(provider),
        KnowledgeGraphConfig {
            enabled: true,
            ..KnowledgeGraphConfig::default()
        },
    )
    .with_jev(Arc::new(jev));
    let facts = graph
        .facts_for_prompt(
            "Which editor does the user prefer?",
            &rushdino_knowledge_graph::FactScope::All,
            4,
        )
        .await
        .expect("selected facts");
    assert_eq!(
        facts.len(),
        1,
        "65 high-confidence distractor facts must not crowd the chosen fact out of the candidates"
    );
    assert!(facts[0].contains(CHOSEN_MARKER));
    let skipped = graph
        .ingest_text(
            "conversation_message",
            "greeting-1",
            "Hello, how are you?",
            None,
        )
        .await
        .expect("greeting admission");
    assert_eq!(skipped.skipped, 1);
    assert_eq!(skipped.ingested, 0);
    server.abort();
}

#[tokio::test]
async fn typesafe_credential_is_persisted_and_redacted() {
    let home = tempfile::tempdir().expect("temp home");
    let profile = ProviderProfile {
        id: "offline-ollama".to_owned(),
        name: "Offline Ollama".to_owned(),
        provider_kind: Provider::Ollama,
        auth_method: AuthMethod::None,
        base_url: Some("http://127.0.0.1:11434".to_owned()),
    };
    let app = support::create_test_app(home.path(), vec![profile], "llama3.2").await;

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
        .route("/v1/chat/completions", post(mock_completions))
        .with_state(captured.clone());
    let provider_server = tokio::spawn(async move {
        axum::serve(provider_listener, provider_app)
            .await
            .expect("serve provider stub")
    });

    let home = tempfile::tempdir().expect("temp home");
    std::fs::write(
        home.path().join("MEMORY.md"),
        "The user prefers Neovim for editing.",
    )
    .expect("memory file");
    let profile = ProviderProfile {
        id: "offline-ollama".to_owned(),
        name: "Offline Ollama".to_owned(),
        provider_kind: Provider::Ollama,
        auth_method: AuthMethod::None,
        base_url: Some(provider_url),
    };
    let config = AppConfig {
        profiles: vec![profile],
        chat_model_choice: Some(support::chat_on("offline-ollama", "llama3.2")),
        agent: rushdino_common::config::AgentSection {
            jev: true,
            tool_selection: rushdino_common::config::ToolSelection::Jev,
            ..Default::default()
        },
        ..AppConfig::default()
    };
    let credentials = CredentialsConfig {
        typesafe_api_key: Some("jev-test-key".to_owned()),
        ..CredentialsConfig::default()
    };
    let previous_endpoint = std::env::var_os("TYPESAFE_ENDPOINT");
    std::env::set_var("TYPESAFE_ENDPOINT", &jev_endpoint);
    let app = support::build_test_app(home.path(), config, credentials).await;
    if let Some(previous) = previous_endpoint {
        std::env::set_var("TYPESAFE_ENDPOINT", previous);
    } else {
        std::env::remove_var("TYPESAFE_ENDPOINT");
    }
    let app_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind app");
    let app_url = format!("http://{}", app_listener.local_addr().expect("app address"));
    let app_server =
        tokio::spawn(async move { axum::serve(app_listener, app).await.expect("serve app") });

    let response = reqwest::Client::new()
        .post(format!("{app_url}/api/chat"))
        .json(&json!({"message": "Which editor does the user prefer?"}))
        .send()
        .await
        .expect("chat request");
    assert!(
        response.status().is_success(),
        "chat status: {}",
        response.status()
    );
    let _ = response.bytes().await.expect("chat body");
    let requests = captured.lock().expect("captured requests");
    let provider_request = requests.first().expect("provider request");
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
    let selected_tools: Vec<_> = provider_request["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|tool| tool["function"]["name"].as_str().expect("tool name"))
        .collect();
    assert!(
        selected_tools.contains(&"memory_search"),
        "Jev preloads a tool before the first provider request"
    );
    assert!(
        selected_tools.contains(&"tool_search"),
        "agent can still find additional tools"
    );
    assert!(!selected_tools.contains(&"web_search"));
    let artifact = json!({
        "preselected_tools": selected_tools,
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

    app_server.abort();
    provider_server.abort();
    jev_server.abort();
}
