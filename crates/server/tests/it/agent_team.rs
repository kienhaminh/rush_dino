use std::{path::Path, sync::Arc};

use axum::{
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode},
};
use rushdino_common::{
    AppConfig, CredentialsConfig,
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    db, init,
};

use serde_json::{Value, json};
use tower::util::ServiceExt;

async fn create_test_app(home: &Path) -> axum::Router {
    create_test_app_with_state(home).await.0
}

async fn create_test_app_with_state(home: &Path) -> (axum::Router, rushdino_server::AppState) {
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
    let mock = crate::support::signed::serve(
        axum::Router::new().merge(crate::support::responses_mock::routes(
            axum::routing::post(|axum::Json(_body): axum::Json<Value>| async {
                let chunk = json!({"choices":[{"index":0,"delta":{"content":"Done."},"finish_reason":"stop"}]});
                format!("data: {chunk}\n\ndata: [DONE]\n\n")
            }),
        )),
    ).await;
    let profile = ProviderProfile {
        id: "offline-ollama".to_owned(),
        name: "OpenAI test mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{mock}/v1")),
    };
    config.profiles = vec![profile];
    config.chat_model_choice = Some(crate::support::chat_on("offline-ollama", "gpt-6.1-terra"));
    config.save_to_path(&config_path).expect("save config");

    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "offline-ollama".to_owned(),
        ProfileSecrets {
            api_key: Some("test-key".to_owned()),
            ..Default::default()
        },
    );
    credentials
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

    let (app, state) = rushdino_server::build_app_with_state(
        Arc::new(config),
        Arc::new(credentials),
        config_path,
        credentials_path,
        pool,
    )
    .await
    .expect("build app");
    (
        crate::support::signed::sign_as_operator(app, state.hmac_auth.secret.clone()),
        state,
    )
}

const TOKEN: &str = rushdino_agent::caller_tokens::CALLER_TOKEN_HEADER;

/// The JSON an agent's shell used to report itself in.
fn caller_json(caller: &rushdino_agent::caller::Caller) -> String {
    serde_json::to_string(caller).unwrap()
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
    assert!(
        created["resolvedModel"]
            .as_str()
            .is_some_and(|m| !m.is_empty())
    );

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
async fn team_activity_lists_pages_filters_and_reads_messages_without_mutating_them() {
    let home =
        std::env::temp_dir().join(format!("rushdino-team-activity-{}", uuid::Uuid::new_v4()));
    let app = create_test_app(&home).await;
    let pool = db::init_pool(&home.join("data.db"))
        .await
        .expect("open pool");
    let rows = [
        (
            "page-a",
            "other",
            "receiver",
            "2026-01-01T00:00:00.000Z",
            "processed",
            None,
        ),
        (
            "page-b",
            "someone",
            "watch",
            "2026-01-01T00:00:00.000Z",
            "failed",
            None,
        ),
        (
            "page-c",
            "watch",
            "someone",
            "2026-01-01T00:00:01.000Z",
            "failed",
            None,
        ),
        (
            "detail-parent",
            "sender",
            "receiver",
            "2026-01-01T00:00:02.000Z",
            "processed",
            None,
        ),
        (
            "reply-older",
            "receiver",
            "sender",
            "2026-01-01T00:00:03.000Z",
            "processed",
            Some("detail-parent"),
        ),
        (
            "reply-newer",
            "sender",
            "receiver",
            "2026-01-01T00:00:04.000Z",
            "failed",
            Some("detail-parent"),
        ),
        (
            "busy-processing",
            "someone",
            "busy",
            "2024-01-02T00:00:00.000Z",
            "processing",
            None,
        ),
        (
            "busy-pending",
            "someone",
            "busy",
            "2024-01-01T00:00:00.000Z",
            "pending",
            None,
        ),
    ];
    for (id, from, to, created_at, state, reply_to) in rows {
        sqlx::query(
            "INSERT INTO agent_messages (id, from_agent, to_agent, content, read, state, reply_to_message_id, failure_reason, created_at, queue_key) \
             VALUES (?, ?, ?, ?, 0, ?, ?, NULL, ?, ?)",
        )
        .bind(id)
        .bind(from)
        .bind(to)
        .bind(format!("content for {id}"))
        .bind(state)
        .bind(reply_to)
        .bind(created_at)
        .bind(to)
        .execute(&pool)
        .await
        .expect("seed activity message");
    }
    sqlx::query(
        "INSERT INTO agent_messages (id, from_agent, to_agent, content, read, state, reply_to_message_id, failure_reason, created_at, queue_key) \
         VALUES ('many-parent', 'sender', 'receiver', 'parent', 0, 'processed', NULL, NULL, '2025-01-01T00:00:00.000Z', 'receiver')",
    )
    .execute(&pool)
    .await
    .expect("seed parent with many replies");
    for index in 0..101 {
        let id = format!("many-reply-{index:03}");
        sqlx::query(
            "INSERT INTO agent_messages (id, from_agent, to_agent, content, read, state, reply_to_message_id, failure_reason, created_at, queue_key) \
             VALUES (?, 'receiver', 'sender', 'reply', 0, 'processed', 'many-parent', NULL, '2025-01-02T00:00:00.000Z', 'sender')",
        )
        .bind(id)
        .execute(&pool)
        .await
        .expect("seed bounded reply list");
    }

    let (_, first) = send_json(&app, Method::GET, "/api/team-activity?limit=5", json!({})).await;
    assert_eq!(
        first["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "reply-newer",
            "reply-older",
            "detail-parent",
            "page-c",
            "page-b"
        ]
    );
    let next_cursor = first["nextCursor"]
        .as_str()
        .expect("a second page should be available")
        .to_owned();
    let (_, second) = send_json(
        &app,
        Method::GET,
        &format!("/api/team-activity?limit=5&before={next_cursor}"),
        json!({}),
    )
    .await;
    assert_eq!(
        second["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "page-a",
            "many-reply-100",
            "many-reply-099",
            "many-reply-098",
            "many-reply-097"
        ]
    );

    let (_, default_page) = send_json(&app, Method::GET, "/api/team-activity", json!({})).await;
    assert_eq!(default_page["items"].as_array().unwrap().len(), 50);
    assert!(default_page["nextCursor"].is_string());

    let (_, filtered) = send_json(
        &app,
        Method::GET,
        "/api/team-activity?agent=watch&state=failed",
        json!({}),
    )
    .await;
    assert_eq!(
        filtered["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["page-c", "page-b"]
    );
    assert_eq!(filtered["nextCursor"], Value::Null);
    assert_eq!(filtered["items"][0]["from_agent"], "watch");
    assert_eq!(filtered["items"][1]["to_agent"], "watch");

    for (state, id) in [
        ("processing", "busy-processing"),
        ("pending", "busy-pending"),
    ] {
        let (_, status_filtered) = send_json(
            &app,
            Method::GET,
            &format!("/api/team-activity?agent=busy&state={state}"),
            json!({}),
        )
        .await;
        assert_eq!(status_filtered["items"].as_array().unwrap().len(), 1);
        assert_eq!(status_filtered["items"][0]["id"], id);
    }

    let (status, detail) = send_json(
        &app,
        Method::GET,
        "/api/team-activity/detail-parent",
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["message"]["id"], "detail-parent");
    assert_eq!(
        detail["replies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["reply-older", "reply-newer"]
    );
    assert_eq!(detail["repliesTruncated"], false);
    assert_eq!(detail["message"]["read"], false);

    let (_, bounded_detail) = send_json(
        &app,
        Method::GET,
        "/api/team-activity/many-parent",
        json!({}),
    )
    .await;
    assert_eq!(bounded_detail["replies"].as_array().unwrap().len(), 100);
    assert_eq!(bounded_detail["replies"][0]["id"], "many-reply-000");
    assert_eq!(bounded_detail["replies"][99]["id"], "many-reply-099");
    assert_eq!(bounded_detail["repliesTruncated"], true);

    // `since` keeps messages at or after an instant, in any RFC 3339 offset.
    let (_, recent) = send_json(
        &app,
        Method::GET,
        "/api/team-activity?since=2026-01-01T07:00:02%2B07:00",
        json!({}),
    )
    .await;
    assert_eq!(
        recent["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["reply-newer", "reply-older", "detail-parent"]
    );
    assert!(recent["nextCursor"].is_null());

    for uri in [
        "/api/team-activity?since=yesterday",
        "/api/team-activity?limit=0",
        "/api/team-activity?limit=101",
        "/api/team-activity?state=unknown",
        "/api/team-activity?before=not-a-cursor",
    ] {
        let (status, _) = send_json(&app, Method::GET, uri, json!({})).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}");
    }
    let (status, _) = send_json(&app, Method::GET, "/api/team-activity/missing", json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let unchanged: Vec<(String, i32, String)> = sqlx::query_as(
        "SELECT id, read, state FROM agent_messages WHERE id NOT LIKE 'many-%' ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .expect("read stored state after GET requests");
    assert_eq!(
        unchanged,
        [
            ("busy-pending".to_owned(), 0, "pending".to_owned()),
            ("busy-processing".to_owned(), 0, "processing".to_owned()),
            ("detail-parent".to_owned(), 0, "processed".to_owned()),
            ("page-a".to_owned(), 0, "processed".to_owned()),
            ("page-b".to_owned(), 0, "failed".to_owned()),
            ("page-c".to_owned(), 0, "failed".to_owned()),
            ("reply-newer".to_owned(), 0, "failed".to_owned()),
            ("reply-older".to_owned(), 0, "processed".to_owned()),
        ]
    );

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
    assert!(
        assigned["assignmentId"]
            .as_str()
            .is_some_and(|id| !id.is_empty())
    );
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

#[tokio::test]
async fn team_activity_excludes_internal_project_coordination_but_keeps_teammate_handoffs() {
    let home = std::env::temp_dir().join(format!(
        "rushdino-internal-activity-{}",
        uuid::Uuid::new_v4()
    ));
    let app = create_test_app(&home).await;
    let pool = db::init_pool(&home.join("data.db")).await.unwrap();
    for (id, recipient, source) in [
        ("internal", "main", "project_main"),
        ("handoff", "rex", "project_pm"),
    ] {
        sqlx::query("INSERT INTO runtime_runs (id,kind,state,title,provider,model,source,created_at,updated_at) VALUES (?,'assistant','completed','test','test','test',?,'2026-01-01','2026-01-01')")
            .bind(id).bind(source).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO agent_messages (id,from_agent,to_agent,content,state,created_at,queue_key) VALUES (?,'main',?,'task','processed','2026-01-01',?)")
            .bind(id).bind(recipient).bind(recipient).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO project_requests (message_id,run_id) VALUES (?,?)")
            .bind(id)
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
    }
    for uri in [
        "/api/team-activity?limit=1",
        "/api/team-activity?agent=main&state=processed",
    ] {
        let (status, page) = send_json(&app, Method::GET, uri, json!({})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(page["items"].as_array().unwrap().len(), 1);
        assert_eq!(page["items"][0]["id"], "handoff");
        assert!(page["nextCursor"].is_null());
    }
    let (status, _) = send_json(&app, Method::GET, "/api/team-activity/internal", json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, detail) =
        send_json(&app, Method::GET, "/api/team-activity/handoff", json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["message"]["to_agent"], "rex");
    let remaining: i64 = sqlx::query_scalar("SELECT count(*) FROM project_requests")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        remaining, 2,
        "viewing activity must retain durable queue jobs"
    );
    pool.close().await;
    let _ = std::fs::remove_dir_all(home);
}

/// `rushdino agent message` and `memory search` from a teammate's shell (ADR 0045, 0046, 0061):
/// the shell's caller token makes the server send as that teammate, queued under the conversation
/// it works for. A token the server did not issue, or has revoked, is refused and never becomes
/// the operator; the old self-reported caller header names nobody.
#[tokio::test]
async fn the_cli_messages_a_teammate_as_the_agent_whose_shell_ran_it() {
    let home = std::env::temp_dir().join(format!("rushdino-team-cli-{}", uuid::Uuid::new_v4()));
    let (app, state) = create_test_app_with_state(&home).await;
    for name in ["cli sender", "cli receiver"] {
        let (status, created) = send_json(
            &app,
            Method::POST,
            "/api/agents",
            json!({"name": name, "description": "probe", "systemPrompt": "Probe.",
                   "tools": "read, bash", "inboxEnabled": false}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created}");
    }
    let caller = rushdino_agent::caller::Caller {
        actor: "cli-sender".into(),
        conversation: Some("desktop".into()),
        ..Default::default()
    };
    let send = |name: &'static str, value: String| {
        let app = app.clone();
        async move {
            let response = app
                .oneshot(
                    Request::builder()
                        .method(Method::POST)
                        .uri("/api/agent-tools/inbox")
                        .header("content-type", "application/json")
                        .header(name, value)
                        .body(Body::from(
                            json!({"args": {"action": "send", "to": "cli-receiver",
                                            "content": "Rows are clean.", "permissionPolicy": "full_access"}})
                            .to_string(),
                        ))
                        .unwrap(),
                )
                .await
                .unwrap();
            let status = response.status();
            let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
            (status, String::from_utf8_lossy(&body).into_owned())
        }
    };
    let token = crate::support::caller_token(&state, caller.clone());
    let (status, body) = send(TOKEN, token.secret().to_owned()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("cli-receiver"), "{body}");
    let full_access = crate::support::caller_token(
        &state,
        rushdino_agent::caller::Caller {
            permission_policy: rushdino_agent::caller::PermissionPolicy::FullAccess,
            ..caller.clone()
        },
    );
    let (status, body) = send(TOKEN, full_access.secret().to_owned()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("cli-receiver"), "{body}");
    // The process-wide Standard policy is authoritative; a caller token cannot override it.
    for (method, path) in [
        (Method::POST, "/api/processes"),
        (Method::POST, "/api/chat"),
        (Method::PATCH, "/api/config"),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header("content-type", "application/json")
                    .header(TOKEN, full_access.secret())
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path}");
    }
    // Unknown, forged and revoked tokens are refused outright.
    for forged in [
        "not a token".to_owned(),
        format!("rdct_{}", "0".repeat(64)),
        caller_json(&caller),
    ] {
        let (status, body) = send(TOKEN, forged.clone()).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{forged}: {body}");
    }
    let live = token.secret().to_owned();
    let revoked_token = crate::support::caller_token(&state, caller.clone());
    let revoked_secret = revoked_token.secret().to_owned();
    drop(revoked_token);
    let (status, _) = send(TOKEN, revoked_secret).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // The old header names nobody: without HMAC this server takes the call as the operator,
    // which sends as Main, not as the agent the header claims.
    let (status, body) = send("x-rushdino-caller", caller_json(&caller)).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // A teammate reads Memory itself; there is no asking Main (ADR 0046).
    std::fs::write(
        home.join("MEMORY.md"),
        "# Preferences\nThe user drinks oolong tea.\n",
    )
    .unwrap();
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/agent-tools/memory")
                .header("content-type", "application/json")
                .header(TOKEN, live.as_str())
                .body(Body::from(json!({"args": {"query": "oolong"}}).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let recalled = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let recalled = String::from_utf8_lossy(&recalled);
    assert_eq!(status, StatusCode::OK, "{recalled}");
    assert!(recalled.contains("oolong"), "{recalled}");

    // An agent working in one Project cannot read another Project's layer by naming it (ADR 0048).
    let in_project = crate::support::caller_token(
        &state,
        rushdino_agent::caller::Caller {
            project: Some("project-a".into()),
            ..caller.clone()
        },
    );
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/agent-tools/memory")
                .header("content-type", "application/json")
                .header(TOKEN, in_project.secret())
                .body(Body::from(
                    json!({"args": {"query": "oolong"}, "projectId": "project-b"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(response.status().is_client_error(), "{}", response.status());
    assert_ne!(response.status(), StatusCode::UNAUTHORIZED);
    drop(token);

    let pool = db::init_pool(&home.join("data.db")).await.unwrap();
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT from_agent, queue_key, permission_policy FROM agent_messages WHERE to_agent = 'cli-receiver' ORDER BY created_at",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert_eq!(
        rows[0],
        (
            "cli-sender".into(),
            "cli-receiver@desktop".into(),
            "standard".into()
        )
    );
    assert_eq!(
        rows[1],
        (
            "cli-sender".into(),
            "cli-receiver@desktop".into(),
            "standard".into()
        )
    );
    assert_eq!(
        rows[2],
        (
            "main".into(),
            "cli-receiver@desktop".into(),
            "standard".into()
        )
    );
    pool.close().await;
    let _ = std::fs::remove_dir_all(home);
}

/// Sessions say which Project they belong to (ADR 0049): each carries its layer and Project name,
/// `?project=` and `?global=true` filter, and an agent calling from inside a Project sees only that
/// Project's sessions and general ones, even when it asks for another by id.
#[tokio::test]
async fn sessions_are_marked_and_scoped_by_project() {
    let home = std::env::temp_dir().join(format!("rushdino-sessions-{}", uuid::Uuid::new_v4()));
    let (app, state) = create_test_app_with_state(&home).await;
    let pool = db::init_pool(&home.join("data.db")).await.unwrap();
    for (id, name) in [("p-a", "Billing"), ("p-b", "Shop")] {
        sqlx::query(
            "INSERT INTO projects (id,name,created_at,updated_at) VALUES (?,?,'now','now')",
        )
        .bind(id)
        .bind(name)
        .execute(&pool)
        .await
        .unwrap();
    }
    for (id, project) in [
        ("general-chat", None),
        ("a-chat", Some("p-a")),
        ("b-chat", Some("p-b")),
    ] {
        sqlx::query(
            "INSERT INTO conversations (id,title,created_at,updated_at,kind,owner_id,source,project_id) \
             VALUES (?,?,'2026-10-01T00:00:00Z','2026-10-01T00:00:00Z','user','local','desktop',?)",
        )
        .bind(id)
        .bind(id)
        .bind(project)
        .execute(&pool)
        .await
        .unwrap();
    }
    pool.close().await;
    let get = |uri: String, caller: Option<String>| {
        let app = app.clone();
        async move {
            let mut request = Request::builder().method(Method::GET).uri(uri);
            if let Some(caller) = caller {
                request = request.header(TOKEN, caller);
            }
            let response = app
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap();
            let status = response.status();
            let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
            (
                status,
                serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null),
            )
        }
    };
    let ours = |list: &Value| -> Vec<(String, String, Option<String>)> {
        let mut found: Vec<_> = list["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["id"].as_str().is_some_and(|id| id.ends_with("-chat")))
            .map(|item| {
                (
                    item["id"].as_str().unwrap().to_owned(),
                    item["layer"].as_str().unwrap().to_owned(),
                    item["projectName"].as_str().map(str::to_owned),
                )
            })
            .collect();
        found.sort();
        found
    };
    let row = |id: &str, layer: &str, name: Option<&str>| {
        (id.to_owned(), layer.to_owned(), name.map(str::to_owned))
    };

    let (status, all) = get("/api/sessions".into(), None).await;
    assert_eq!(status, StatusCode::OK, "{all}");
    assert_eq!(
        ours(&all),
        vec![
            row("a-chat", "project", Some("Billing")),
            row("b-chat", "project", Some("Shop")),
            row("general-chat", "global", None),
        ]
    );
    let (_, billing) = get("/api/sessions?project=p-a".into(), None).await;
    assert_eq!(
        ours(&billing),
        vec![row("a-chat", "project", Some("Billing"))]
    );
    let (_, general) = get("/api/sessions?global=true".into(), None).await;
    assert_eq!(ours(&general), vec![row("general-chat", "global", None)]);

    let in_billing_token = crate::support::caller_token(
        &state,
        rushdino_agent::caller::Caller {
            actor: "bronto".into(),
            project: Some("p-a".into()),
            ..Default::default()
        },
    );
    let in_billing = in_billing_token.secret().to_owned();
    // A Project agent sees only its Project's sessions, not the operator's general ones
    // (ADR 0064).
    let (_, seen) = get("/api/sessions".into(), Some(in_billing.clone())).await;
    assert_eq!(ours(&seen), vec![row("a-chat", "project", Some("Billing"))]);
    for hidden in ["b-chat", "general-chat"] {
        let (status, _) = get(format!("/api/sessions/{hidden}"), Some(in_billing.clone())).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{hidden}");
    }
    // Main in that Project also sees general sessions (ADR 0049).
    let main_in_billing_token = crate::support::caller_token(
        &state,
        rushdino_agent::caller::Caller {
            actor: "main".into(),
            project: Some("p-a".into()),
            turn: rushdino_agent::caller::Turn::Main,
            ..Default::default()
        },
    );
    let (_, seen) = get(
        "/api/sessions".into(),
        Some(main_in_billing_token.secret().to_owned()),
    )
    .await;
    assert_eq!(
        ours(&seen),
        vec![
            row("a-chat", "project", Some("Billing")),
            row("general-chat", "global", None),
        ]
    );
    let (status, own) = get("/api/sessions/a-chat".into(), Some(in_billing)).await;
    assert_eq!(status, StatusCode::OK, "{own}");
    assert_eq!(own["session"]["projectName"], "Billing");
    let _ = std::fs::remove_dir_all(home);
}
