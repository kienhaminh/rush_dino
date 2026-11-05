use crate::support;

use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use tower::util::ServiceExt;

async fn send(app: &axum::Router, method: Method, uri: &str, body: Value) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .expect("request"),
        )
        .await
        .expect("response");
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body");
    (
        status,
        serde_json::from_slice(&bytes).expect("json response"),
    )
}

#[tokio::test]
async fn brain_memory_and_fact_management_e2e() {
    let home = tempfile::tempdir().expect("temp home");
    let mock = support::signed::serve(axum::Router::new().merge(support::responses_mock::routes(
        axum::routing::post(|| async { "data: [DONE]\n\n" }),
    )))
    .await;
    let profile = ProviderProfile {
        id: "recorded".to_owned(),
        name: "Recorded OpenAI".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{mock}/v1")),
    };
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("home");
    let config_path = home.path().join("config.toml");
    let mut config = AppConfig::load_from_path(&config_path).expect("config");
    config.profiles = vec![profile];
    config.chat_model_choice = Some(support::chat_on("recorded", "gpt-6.1-terra"));
    config.knowledge_graph.enabled = true;
    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "recorded".into(),
        ProfileSecrets {
            api_key: Some("test-key".into()),
            ..Default::default()
        },
    );
    let app = support::build_test_app(home.path(), config, credentials).await;

    let (status, saved) = send(
        &app,
        Method::PATCH,
        "/api/system/soul-memory/file",
        json!({"filename": "MEMORY.md", "content": "# Preferences\nConcise answers\n"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["content"], "# Preferences\nConcise answers\n");
    let (status, refused) = send(
        &app,
        Method::PATCH,
        "/api/system/soul-memory/file",
        json!({"filename": "IDENTITY.md", "content": "x".repeat(2_001)}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        refused.to_string().contains("the limit is 2000"),
        "{refused}"
    );

    let note_path = "/api/system/soul-memory/daily/2024-02-29";
    let (status, note) = send(
        &app,
        Method::PUT,
        note_path,
        json!({"content": "First note"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(note["name"], "memory/daily/2024-02-29.md");
    let (status, note) = send(
        &app,
        Method::PUT,
        note_path,
        json!({"content": "Updated note"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(note["content"], "Updated note");
    let (status, _) = send(
        &app,
        Method::PUT,
        "/api/system/soul-memory/daily/2024-02-30",
        json!({"content": "Invalid"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, state) = send(&app, Method::GET, "/api/system/soul-memory", json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        state["memory"]["content"],
        "# Preferences\nConcise answers\n"
    );
    assert!(
        state["dailyFiles"]
            .as_array()
            .expect("daily files")
            .iter()
            .any(|file| file["content"] == "Updated note")
    );

    let pool = rushdino_common::db::init_pool(&home.path().join("data.db"))
        .await
        .expect("graph database");
    sqlx::query("INSERT INTO kg_entities (id, canonical_name, normalized_name, first_seen_at, last_seen_at) VALUES ('subject', 'RushDino', 'rushdino', '2024-02-29', '2024-02-29'), ('object', 'macOS', 'macos', '2024-02-29', '2024-02-29')")
        .execute(&pool)
        .await
        .expect("entities");
    sqlx::query("INSERT INTO kg_relations (id, subject_entity_id, predicate, object_entity_id, confidence, support_count, first_seen_at, last_seen_at) VALUES ('fact-1', 'subject', 'runs_on', 'object', 0.9, 1, '2024-02-29', '2024-02-29')")
        .execute(&pool)
        .await
        .expect("relation");
    sqlx::query("INSERT INTO kg_sources (id, source_type, source_ref, content_hash, updated_at) VALUES ('source-1', 'conversation_message', 'message-1', 'hash-1', '2024-02-29')")
        .execute(&pool)
        .await
        .expect("source");
    sqlx::query("INSERT INTO kg_relation_evidence (id, relation_id, source_id, snippet, created_at) VALUES ('evidence-1', 'fact-1', 'source-1', 'RushDino runs on macOS', '2024-02-29')")
        .execute(&pool)
        .await
        .expect("evidence");

    let (status, facts) = send(&app, Method::GET, "/api/graph/facts?q=RushDino", json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(facts["items"][0]["id"], "fact-1");
    assert_eq!(facts["items"][0]["support_count"], 1);
    assert_eq!(facts["items"][0]["evidence"][0], "RushDino runs on macOS");
    let (status, removed) = send(&app, Method::DELETE, "/api/graph/facts/fact-1", json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(removed["deleted"], true);
    let (status, facts) = send(&app, Method::GET, "/api/graph/facts?q=RushDino", json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert!(facts["items"].as_array().expect("facts").is_empty());
    let evidence_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM kg_relation_evidence WHERE relation_id = 'fact-1'",
    )
    .fetch_one(&pool)
    .await
    .expect("evidence count");
    assert_eq!(evidence_count, 0);
    let (status, _) = send(&app, Method::DELETE, "/api/graph/facts/fact-1", json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
