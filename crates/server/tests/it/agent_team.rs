use std::{path::Path, sync::Arc};

use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
};
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    db, init, AppConfig, CredentialsConfig,
};
use rushdino_server::build_app;
use serde_json::{json, Value};
use tower::util::ServiceExt;

async fn create_test_app(home: &Path) -> axum::Router {
    init::ensure_rushdino_dir_at(home).expect("create rushdino home");
    std::fs::write(
        home.join("agents").join("data-analyst.md"),
        "---\nname: data-analyst\ndescription: Interprets local datasets\nicon: 📊\ntools: bash, read, glob, grep, agent_inbox\ninbox_enabled: true\n---\n\nYou analyze local files.\n",
    )
    .expect("seed data-analyst");
    std::fs::write(
        home.join("agents").join("writer.md"),
        "---\nname: writer\ndescription: Turns notes into prose\ninbox_enabled: true\n---\n\nYou write.\n",
    )
    .expect("seed writer");

    let config_path = home.join("config.toml");
    let credentials_path = home.join("credentials.toml");

    let mut config = AppConfig::load_from_path(&config_path).expect("load default config");
    let profile = ProviderProfile {
        id: "offline-ollama".to_owned(),
        name: "Offline Ollama".to_owned(),
        provider_kind: Provider::Ollama,
        auth_method: AuthMethod::None,
        default_model: "llama3.2".to_owned(),
        base_url: Some("http://127.0.0.1:11434".to_owned()),
    };
    config.background_model = Some(rushdino_common::config::BackgroundModel::new(
        profile.id.clone(),
        profile.default_model.clone(),
    ));
    config.profiles = vec![profile];
    config.save_to_path(&config_path).expect("save config");

    CredentialsConfig::default()
        .save_to_path(&credentials_path)
        .expect("save credentials");

    let pool = Arc::new(
        db::init_pool(&home.join("data.db"))
            .await
            .expect("init pool"),
    );
    db::run_migrations(pool.as_ref())
        .await
        .expect("run migrations");

    build_app(
        Arc::new(config),
        Arc::new(CredentialsConfig::default()),
        config_path,
        credentials_path,
        pool,
    )
    .await
    .expect("build app")
}

async fn send_json(
    app: &axum::Router,
    method: Method,
    uri: &str,
    body: Value,
) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .expect("build request"),
        )
        .await
        .expect("send request");
    let status = response.status();
    let payload = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("read response body");
    (
        status,
        serde_json::from_slice(&payload).expect("response should be json"),
    )
}

/// Reads an agent inbox straight from the database the app writes to.
async fn inbox(home: &Path, agent: &str) -> Vec<(String, String, String)> {
    let pool = db::init_pool(&home.join("data.db"))
        .await
        .expect("open pool");
    sqlx::query_as(
        "SELECT id, from_agent, to_agent FROM agent_messages WHERE to_agent = ? ORDER BY created_at",
    )
    .bind(agent)
    .fetch_all(&pool)
    .await
    .expect("read inbox")
}

#[tokio::test]
async fn persist_then_list_returns_new_teammate_with_role() {
    let home = std::env::temp_dir().join(format!("rushdino-team-persist-{}", uuid::Uuid::new_v4()));
    let app = create_test_app(&home).await;
    let role = "Cleans local CSV files and reports row counts";

    let (status, created) = send_json(
        &app,
        Method::POST,
        "/api/agents",
        json!({
            "name": "csv wrangler",
            "description": role,
            "systemPrompt": "You clean CSVs on this machine.",
            "dataCapable": true,
            "claimTags": "csv, tabular, clean"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(created["id"], "csv-wrangler");
    assert_eq!(created["description"], role);
    assert_eq!(created["dataCapable"], true);
    assert_eq!(created["claimTags"], "csv, tabular, clean");
    let assigned = created["temperament"]
        .as_str()
        .expect("an operator-created teammate is given a personality");
    assert_eq!(
        assigned,
        rushdino_agent::default_temperament("csv-wrangler")
    );
    assert!(rushdino_agent::DEFAULT_TEMPERAMENTS.contains(&assigned));

    let (status, listed) = send_json(&app, Method::GET, "/api/agents", json!({})).await;
    assert_eq!(status, StatusCode::OK);
    let items = listed["items"].as_array().expect("items");
    let found = items
        .iter()
        .find(|item| item["id"] == "csv-wrangler")
        .expect("persisted teammate should appear in GET /api/agents");
    assert_eq!(found["description"], role);
    assert_eq!(found["dataCapable"], true);
    assert_eq!(found["claimTags"], "csv, tabular, clean");
    assert_eq!(found["temperament"], assigned);

    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn a_chosen_temperament_is_kept_and_never_changed_through_the_api() {
    let home = std::env::temp_dir().join(format!(
        "rushdino-team-temperament-{}",
        uuid::Uuid::new_v4()
    ));
    let app = create_test_app(&home).await;
    let post = |body: Value| send_json(&app, Method::POST, "/api/agents", body);

    let (status, created) = post(json!({
        "name": "bo", "description": "Keeps the books", "systemPrompt": "You keep the books.",
        "temperament": "khó tính, chăm chỉ", "create": true
    }))
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(created["temperament"], "khó tính, chăm chỉ");

    let (_, renamed) = post(json!({"name": "bo", "description": "Keeps the books tidily"})).await;
    assert_eq!(renamed["description"], "Keeps the books tidily");
    assert_eq!(
        renamed["temperament"], "khó tính, chăm chỉ",
        "an update that names none keeps the personality"
    );

    let (status, same) = post(json!({"name": "bo", "description": "Keeps the books tidily", "temperament": "khó tính, chăm chỉ"})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(same["temperament"], "khó tính, chăm chỉ");
    let (status, refused) =
        post(json!({"name": "bo", "description": "Keeps the books tidily", "temperament": "calm"}))
            .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "a personality never changes: {refused}"
    );

    for bad in ["", "eager\ninbox_enabled: true"] {
        let (status, _) = post(json!({"name": "bo", "description": "x", "temperament": bad})).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad:?}");
    }
    let (_, listed) = send_json(&app, Method::GET, "/api/agents", json!({})).await;
    let bo = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == "bo")
        .unwrap();
    assert_eq!(bo["temperament"], "khó tính, chăm chỉ");

    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn a_model_tier_is_set_through_the_api_and_reported_with_the_model_it_resolves_to() {
    let home = std::env::temp_dir().join(format!("rushdino-team-tier-{}", uuid::Uuid::new_v4()));
    let app = create_test_app(&home).await;
    let post = |body: Value| send_json(&app, Method::POST, "/api/agents", body);

    let (status, plain) = post(
        json!({"name": "plain", "description": "Does chores", "systemPrompt": "You do chores."}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        plain.get("modelTier").is_none(),
        "a new agent inherits the default model"
    );
    assert_eq!(plain["modelSource"], "default");

    let (status, created) = post(json!({"name": "thinker", "description": "Reasons hard", "systemPrompt": "You reason.", "modelTier": " Deep "})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(created["modelTier"], "deep");
    assert_eq!(created["modelSource"], "tier");
    assert!(created["resolvedModel"]
        .as_str()
        .is_some_and(|m| !m.is_empty()));

    let (_, kept) = post(json!({"name": "thinker", "description": "Reasons harder"})).await;
    assert_eq!(
        kept["modelTier"], "deep",
        "an update that names none keeps the tier"
    );

    for bad in ["", "medium", "deep\nmodel: x"] {
        let (status, _) =
            post(json!({"name": "thinker", "description": "x", "modelTier": bad})).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad:?}");
    }
    let (_, listed) = send_json(&app, Method::GET, "/api/agents", json!({})).await;
    let thinker = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == "thinker")
        .unwrap();
    assert_eq!(thinker["modelTier"], "deep");
    assert_eq!(thinker["resolvedModel"], created["resolvedModel"]);

    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn create_rejects_an_existing_agent_id() {
    let home = std::env::temp_dir().join(format!("rushdino-team-dup-{}", uuid::Uuid::new_v4()));
    let app = create_test_app(&home).await;
    let before = std::fs::read_to_string(home.join("agents").join("writer.md")).unwrap();

    // "Writer" normalizes to the seeded "writer" id.
    let (status, body) = send_json(
        &app,
        Method::POST,
        "/api/agents",
        json!({ "name": "Writer", "description": "Impostor", "create": true }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body["error"].as_str().unwrap().contains("writer"));
    assert_eq!(
        std::fs::read_to_string(home.join("agents").join("writer.md")).unwrap(),
        before,
        "a rejected create must leave the existing agent untouched"
    );

    let (status, updated) = send_json(
        &app,
        Method::POST,
        "/api/agents",
        json!({ "name": "writer", "description": "Edits prose" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["description"], "Edits prose");

    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn assign_records_chosen_agent_identity() {
    let home = std::env::temp_dir().join(format!("rushdino-team-assign-{}", uuid::Uuid::new_v4()));
    let app = create_test_app(&home).await;

    let (status, assigned) = send_json(
        &app,
        Method::POST,
        "/api/agents/data-analyst/assign",
        json!({ "message": "Count rows in ./sales.csv" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(assigned["agentId"], "data-analyst");
    assert_eq!(assigned["agentName"], "data-analyst");
    assert_eq!(assigned["to"], "data-analyst");
    assert_eq!(assigned["from"], "operator");
    assert_eq!(assigned["message"], "Count rows in ./sales.csv");
    assert!(assigned["assignmentId"]
        .as_str()
        .is_some_and(|id| !id.is_empty()));
    assert_eq!(assigned["conversationId"], "data-analyst");

    let items = inbox(&home, "data-analyst").await;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].0, assigned["assignmentId"].as_str().unwrap());
    assert_eq!(items[0].1, "operator");
    assert_eq!(items[0].2, "data-analyst");

    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn handoff_persists_sender_and_receiver() {
    let home = std::env::temp_dir().join(format!("rushdino-team-handoff-{}", uuid::Uuid::new_v4()));
    let app = create_test_app(&home).await;

    let (status, record) = send_json(
        &app,
        Method::POST,
        "/api/agents/data-analyst/handoff",
        json!({
            "to": "writer",
            "message": "Draft findings from notes.md"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(record["from_agent"], "data-analyst");
    assert_eq!(record["to_agent"], "writer");
    assert_eq!(record["content"], "Draft findings from notes.md");

    let items = inbox(&home, "writer").await;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].0, record["id"].as_str().unwrap());
    assert_eq!(items[0].1, "data-analyst");
    assert_eq!(items[0].2, "writer");

    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn desktop_agents_surface_is_team_hq_not_raw_json_inspector() {
    let src = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../macos/Sources");
    let models =
        std::fs::read_to_string(src.join("RushDinoCore/Models.swift")).expect("Models.swift");
    let rows = std::fs::read_to_string(src.join("RushDinoMac/Views/ResourceListView.swift"))
        .expect("ResourceListView.swift");

    let sections = models
        .split_once("public static let workspaceSections: [Destination] = [")
        .and_then(|(_, rest)| rest.split_once(']'))
        .map(|(list, _)| list)
        .expect("Destination.workspaceSections");
    assert!(
        sections.contains(".agents,"),
        "Agents must be a first-class sidebar destination"
    );
    assert!(
        models.contains("case .agents: \"/api/agents\""),
        "Agents surface must load the shipped agents collection"
    );
    assert!(
        rows.contains("item.displayTitle") && rows.contains("item.displaySubtitle"),
        "Agent rows must render curated titles and subtitles, not raw JSON"
    );
}
