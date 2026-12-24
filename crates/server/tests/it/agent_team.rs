use std::{path::Path, sync::Arc};

use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    db, init, AppConfig, CredentialsConfig,
};

use serde_json::{json, Value};
use tower::util::ServiceExt;

async fn create_test_app(home: &Path) -> axum::Router {
    create_test_app_with_state(home).await.0
}

async fn create_test_app_with_state(home: &Path) -> (axum::Router, rushdino_server::AppState) {
    init::ensure_rushdino_dir_at(home).expect("create rushdino home");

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
        id: "offline-openai".to_owned(),
        name: "OpenAI test mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("{mock}/v1")),
    };
    config.profiles = vec![profile];
    config.chat_model_choice = Some(crate::support::chat_on("offline-openai", "gpt-6.2-astra"));
    config.save_to_path(&config_path).expect("save config");

    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "offline-openai".to_owned(),
        ProfileSecrets {
            access_token: Some("test-key".to_owned()),
            ..Default::default()
        },
    );
    credentials
        .save_to_path(&credentials_path)
        .expect("save credentials");

    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&home.join("data.db"))
            .await
            .expect("init pool"),
    );
    let seed = rushdino_agent::AgentManager::with_pool(pool.clone(), home.join("agents"));
    let mut analyst = crate::support::bot_template(
        "data-analyst",
        "Interprets local datasets",
        "You analyze local files.",
    );
    analyst.icon = Some("📊".to_owned());
    seed.save_bot(&analyst).await.expect("seed data-analyst");
    let writer = crate::support::bot_template("writer", "Turns notes into prose", "You write.");
    seed.save_bot(&writer).await.expect("seed writer");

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
        crate::support::signed::sign_as_operator(app, state.hmac_secret_for_tests().to_vec()),
        state,
    )
}

const FAKE_CALLER_TOKEN: &str =
    "rdct_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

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
    assert!(uuid::Uuid::parse_str(created["id"].as_str().unwrap()).is_ok());
    assert_eq!(created["slug"], "csv-wrangler");
    assert_eq!(created["isMain"], false);
    assert_eq!(created["description"], role);
    assert_eq!(created["dataCapable"], true);
    assert_eq!(created["claimTags"], "csv, tabular, clean");
    let assigned = created["temperament"]
        .as_str()
        .expect("an operator-created teammate is given a personality");
    assert_eq!(
        assigned,
        rushdino_agent::default_temperament(created["id"].as_str().unwrap())
    );
    assert!(rushdino_agent::DEFAULT_TEMPERAMENTS.contains(&assigned));

    let (status, listed) = send_json(&app, Method::GET, "/api/agents", json!({})).await;
    assert_eq!(status, StatusCode::OK);
    let items = listed["items"].as_array().expect("items");
    let found = items
        .iter()
        .find(|item| item["id"] == created["id"])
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
        .find(|i| i["slug"] == "bo")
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
        "a new agent without a tier leaves modelTier unset"
    );
    assert!(plain.get("model").is_none_or(Value::is_null));
    assert_eq!(plain["resolvedModel"], "gpt-6.2-astra");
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
    let plain_read = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["slug"] == "plain")
        .unwrap();
    assert!(plain_read.get("model").is_none_or(Value::is_null));
    assert_eq!(plain_read["resolvedModel"], "gpt-6.2-astra");
    assert_eq!(plain_read["modelSource"], "default");
    let thinker = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["slug"] == "thinker")
        .unwrap();
    assert_eq!(thinker["modelTier"], "deep");
    assert_eq!(thinker["resolvedModel"], created["resolvedModel"]);

    let (status, _) = send_json(
        &app,
        Method::PATCH,
        "/api/config",
        json!({"chat_model_choice": {"profile_id": "offline-openai", "model": "gpt-6.2-sol"}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, refreshed) = send_json(&app, Method::GET, "/api/agents/plain", json!({})).await;
    assert!(refreshed.get("model").is_none_or(Value::is_null));
    assert_eq!(refreshed["resolvedModel"], "gpt-6.2-sol");
    assert_eq!(refreshed["modelSource"], "default");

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

    let store = rushdino_agent::AgentMessageStore::new(pool.clone().into());
    let detail_msg = store.get("detail-parent").await.unwrap().unwrap();
    let (replies, replies_truncated) = store.replies("detail-parent").await.unwrap();
    assert_eq!(detail_msg.id, "detail-parent");
    assert_eq!(
        replies
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        ["reply-older", "reply-newer"]
    );
    assert!(!replies_truncated);
    assert!(!detail_msg.read);

    let (bounded_replies, bounded_truncated) = store.replies("many-parent").await.unwrap();
    assert_eq!(bounded_replies.len(), 100);
    assert_eq!(bounded_replies[0].id, "many-reply-000");
    assert_eq!(bounded_replies[99].id, "many-reply-099");
    assert!(bounded_truncated);
    assert!(store.get("missing").await.unwrap().is_none());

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
    let (app, state) = create_test_app_with_state(&home).await;
    let before: String = sqlx::query_scalar("SELECT description FROM bots WHERE slug='writer'")
        .fetch_one(state.pool().as_ref())
        .await
        .unwrap();

    // "Writer" normalizes to the seeded "writer" id.
    let (status, body) = send_json(
        &app,
        Method::POST,
        "/api/agents",
        json!({ "name": "Writer", "description": "Impostor", "create": true }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let writer_id: String = sqlx::query_scalar("SELECT id FROM bots WHERE slug='writer'")
        .fetch_one(state.pool().as_ref())
        .await
        .unwrap();
    assert!(body["error"].as_str().unwrap().contains(&writer_id));
    let after: String = sqlx::query_scalar("SELECT description FROM bots WHERE slug='writer'")
        .fetch_one(state.pool().as_ref())
        .await
        .unwrap();
    assert_eq!(
        after, before,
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
    let (_, analyst) = send_json(&app, Method::GET, "/api/agents/data-analyst", json!({})).await;
    let analyst_id = analyst["id"].as_str().unwrap();
    assert_eq!(assigned["agentId"], analyst_id);
    assert_eq!(assigned["agentName"], analyst["name"]);
    assert_eq!(assigned["to"], analyst_id);
    assert_eq!(assigned["from"], "operator");
    assert_eq!(assigned["message"], "Count rows in ./sales.csv");
    assert!(assigned["assignmentId"]
        .as_str()
        .is_some_and(|id| !id.is_empty()));
    assert_eq!(assigned["conversationId"], analyst_id);

    let items = inbox(&home, analyst_id).await;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].0, assigned["assignmentId"].as_str().unwrap());
    assert_eq!(items[0].1, "operator");
    assert_eq!(items[0].2, analyst_id);

    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn http_rejects_caller_tokens_while_in_process_memory_and_messaging_work() {
    let home = std::env::temp_dir().join(format!("rushdino-team-cli-{}", uuid::Uuid::new_v4()));
    let (app, state) = create_test_app_with_state(&home).await;
    for name in ["cli sender", "cli receiver"] {
        let (status, created) = send_json(
            &app,
            Method::POST,
            "/api/agents",
            json!({"name": name, "description": "probe", "systemPrompt": "Probe.",
                   "inboxEnabled": false}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created}");
    }

    let (_, sender) = send_json(&app, Method::GET, "/api/agents/cli-sender", json!({})).await;
    let (_, receiver) = send_json(&app, Method::GET, "/api/agents/cli-receiver", json!({})).await;
    let sender_id = sender["id"].as_str().unwrap();
    let receiver_id = receiver["id"].as_str().unwrap();

    // Caller tokens are rejected outright with 401 on all HTTP routes.
    for (method, path) in [
        (Method::POST, "/api/search/memory"),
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
                    .header("x-rushdino-caller-token", FAKE_CALLER_TOKEN)
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
    }

    // In-process message_agent & memory tools execute under ToolExecutionContext without HTTP tokens.
    let engine = state.engine().expect("engine");
    let ctx = rushdino_agent::runtime_context::ToolExecutionContext {
        actor_id: sender_id.into(),
        conversation_id: Some("desktop".into()),
        ..Default::default()
    };
    let sent = engine
        .tool_registry()
        .get("message_agent")
        .expect("message_agent")
        .execute_with_context(
            &ctx,
            json!({
                "to": "cli-receiver",
                "content": "Rows are clean."
            }),
        )
        .await
        .expect("message_agent");
    let sent: Value = serde_json::from_str(&sent).expect("message_agent result");
    assert_eq!(sent["to"], receiver_id);
    assert_eq!(sent["status"], "sent");

    sqlx::query(
        "INSERT INTO derived_records (id,kind,subject,attribute,claim_scope,polarity,text,status,created_at,updated_at,memory_scope) \
         VALUES ('tea','memory','drink','tea','global','positive','The user drinks oolong tea.','active','now','now','general')",
    )
    .execute(state.pool().as_ref())
    .await
    .unwrap();
    let recalled = engine
        .tool_registry()
        .get("memory")
        .expect("memory")
        .execute_with_context(&ctx, json!({"action": "search_memory", "query": "oolong"}))
        .await
        .expect("memory search");
    let recalled: Value = serde_json::from_str(&recalled).expect("recall JSON");
    assert_eq!(
        recalled["memory"][0]["text"], "The user drinks oolong tea.",
        "{recalled}"
    );

    let pool = db::init_pool(&home.join("data.db")).await.unwrap();
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT from_agent, queue_key FROM agent_messages WHERE to_agent = ? ORDER BY created_at",
    )
    .bind(receiver_id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(
        rows[0],
        (sender_id.to_owned(), format!("{receiver_id}@desktop"))
    );
    pool.close().await;
    let _ = std::fs::remove_dir_all(home);
}

#[tokio::test]
async fn editing_personality_preserves_the_bot_and_rename_uses_the_live_name() {
    let home = tempfile::tempdir().unwrap();
    let (app, state) = create_test_app_with_state(home.path()).await;
    let (status, _) = send_json(
        &app,
        Method::POST,
        "/api/agents",
        json!({
            "name": "luna", "displayName": "Luna", "description": "Research",
            "systemPrompt": "You are Luna, an autonomous peer bot. Ask questions.", "greet": false
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let path = "/api/agents/luna";
    let (_, initial) = send_json(&app, Method::GET, path, json!({})).await;
    assert_eq!(initial["systemPrompt"], "Ask questions.");
    let body = "You are curious.\nVerify claims.";
    let (_, edited) = send_json(&app, Method::PATCH, path, json!({"systemPrompt": body})).await;
    assert_eq!(edited["description"], "Research");
    let (_, renamed) = send_json(&app, Method::PATCH, path, json!({"displayName":"Hà"})).await;
    assert_eq!(renamed["systemPrompt"], body);
    assert_eq!(renamed["id"], initial["id"], "rename must retain identity");
    let saved = rushdino_agent::AgentManager::with_pool(state.pool(), home.path().join("agents"));
    saved.hydrate().await.unwrap();
    let bot = saved.get("luna").unwrap();
    let prompt = rushdino_agent::system_prompt::bot_prompt(&bot);
    assert!(prompt.starts_with(&format!("You are Hà.\n\n{body}")));
    assert!(!prompt.contains("Luna"));
    let (_, cleared) = send_json(&app, Method::PATCH, path, json!({"systemPrompt":""})).await;
    assert_eq!(cleared["systemPrompt"], "");
    assert_eq!(cleared["name"], "Hà");
}

#[tokio::test]
async fn replaced_bot_with_same_slug_gets_a_new_identity() {
    let home = tempfile::tempdir().unwrap();
    let (app, state) = create_test_app_with_state(home.path()).await;
    let (status, first) = send_json(
        &app,
        Method::POST,
        "/api/agents",
        json!({
            "name": "reviewer", "displayName": "Reviewer", "create": true, "greet": false
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let first_id = first["id"].as_str().unwrap();
    assert!(uuid::Uuid::parse_str(first_id).is_ok());
    let service =
        rushdino_common::bot_service_identity::resolve(&state.pool(), first_id, "desktop")
            .await
            .unwrap();
    assert_eq!(service.account_id, first_id);
    let workspace = std::path::Path::new(first["workspace"].as_str().unwrap());
    assert!(workspace.ends_with(first_id));
    let (status, renamed) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/agents/{first_id}"),
        json!({"displayName": "Senior reviewer"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{renamed}");
    assert_eq!(renamed["id"], first_id);
    assert_eq!(renamed["slug"], "reviewer");
    assert_eq!(renamed["workspace"], first["workspace"]);
    assert_eq!(
        rushdino_common::bot_service_identity::resolve(&state.pool(), first_id, "desktop")
            .await
            .unwrap()
            .service_identity_id,
        service.service_identity_id
    );
    let (status, _) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/agents/{first_id}"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, replacement) = send_json(
        &app,
        Method::POST,
        "/api/agents",
        json!({
            "name": "reviewer", "displayName": "Reviewer", "create": true, "greet": false
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{replacement}");
    assert_eq!(replacement["slug"], "reviewer");
    assert!(uuid::Uuid::parse_str(replacement["id"].as_str().unwrap()).is_ok());
    assert_ne!(replacement["id"], first_id);
    assert_ne!(replacement["workspace"], first["workspace"]);
    let second_id = replacement["id"].as_str().unwrap();
    let second_service =
        rushdino_common::bot_service_identity::resolve(&state.pool(), second_id, "desktop")
            .await
            .unwrap();
    assert_eq!(second_service.account_id, second_id);
    assert_ne!(
        second_service.service_identity_id,
        service.service_identity_id
    );
    for (method, body) in [
        (Method::GET, json!({})),
        (Method::PATCH, json!({"displayName":"Stale change"})),
        (Method::DELETE, json!({})),
    ] {
        let (status, _) = send_json(&app, method, &format!("/api/agents/{first_id}"), body).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
    let (_, current) = send_json(&app, Method::GET, "/api/agents/reviewer", json!({})).await;
    assert_eq!(current["id"], second_id);
    assert_eq!(current["name"], "Reviewer");
}

#[tokio::test]
async fn main_bot_is_readable_and_editable_in_db_and_protected_from_deletion() {
    let home = std::env::temp_dir().join(format!("rushdino-main-bot-{}", uuid::Uuid::new_v4()));
    let (app, state) = create_test_app_with_state(&home).await;

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/agents/main")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let main_bot: Value = serde_json::from_slice(&body).unwrap();
    assert!(uuid::Uuid::parse_str(main_bot["id"].as_str().unwrap()).is_ok());
    assert_eq!(main_bot["slug"], "main");
    assert_eq!(main_bot["isMain"], true);
    assert_eq!(main_bot["name"], "Dino");
    let defaults = rushdino_agent::agent_manager::default_main_template();
    assert_eq!(main_bot["systemPrompt"], defaults.system_prompt);
    assert_eq!(main_bot["rules"], defaults.rules.unwrap());

    let (status, renamed) = send_json(
        &app,
        Method::POST,
        "/api/agents",
        json!({ "name": "main", "displayName": "Dino Prime" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{renamed}");
    assert_eq!(renamed["id"], main_bot["id"]);
    assert_eq!(renamed["name"], "Dino Prime");
    for key in [
        "description",
        "systemPrompt",
        "rules",
        "avatar",
        "model",
        "inboxEnabled",
    ] {
        assert_eq!(renamed[key], main_bot[key], "{key} changed during rename");
    }
    let (_, fetched) = send_json(&app, Method::GET, "/api/agents/main", json!({})).await;
    assert_eq!(fetched["name"], "Dino Prime");
    let reloaded = rushdino_agent::AgentManager::with_pool(state.pool(), home.join("agents"));
    reloaded.hydrate().await.unwrap();
    let persisted = reloaded.get_main();
    assert_eq!(persisted.id, main_bot["id"].as_str().unwrap());
    assert_eq!(persisted.display_name.as_deref(), Some("Dino Prime"));
    assert_eq!(
        persisted.system_prompt,
        main_bot["systemPrompt"].as_str().unwrap()
    );

    let (status, updated) = send_json(
        &app,
        Method::POST,
        "/api/agents",
        json!({
            "name": "main",
            "displayName": "Dino Prime",
            "description": "Primary workspace coordinator",
            "systemPrompt": "Updated minimal main prompt.",
            "rules": "Keep answers brief.\nCoordinate peers cleanly.",
            "create": false
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["id"], main_bot["id"]);
    assert_eq!(updated["name"], "Dino Prime");
    assert_eq!(updated["systemPrompt"], "Updated minimal main prompt.");
    assert_eq!(
        updated["rules"],
        "Keep answers brief.\nCoordinate peers cleanly."
    );

    let delete_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri("/api/agents/main")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(delete_resp.status(), StatusCode::BAD_REQUEST);

    let list_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/agents")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let list_body = to_bytes(list_resp.into_body(), usize::MAX).await.unwrap();
    let listed: Value = serde_json::from_slice(&list_body).unwrap();
    assert!(
        !listed["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["id"] == main_bot["id"]),
        "GET /api/agents should list peer bots only, not duplicate main: {listed}"
    );

    let _ = std::fs::remove_dir_all(home);
}

#[tokio::test]
async fn per_bot_memory_api_persists_and_stays_isolated_from_global_recall() {
    let home = std::env::temp_dir().join(format!("rushdino-bot-memory-{}", uuid::Uuid::new_v4()));
    let (app, state) = create_test_app_with_state(&home).await;

    let create_req = Request::builder()
        .method(Method::POST)
        .uri("/api/agents")
        .header("content-type", "application/json")
        .body(Body::from(
            json!({
                "name": "research-scout",
                "description": "Monitors RFCs",
                "create": true
            })
            .to_string(),
        ))
        .unwrap();
    let create_resp = app.clone().oneshot(create_req).await.unwrap();
    assert_eq!(create_resp.status(), StatusCode::OK);

    let task_memory = rushdino_agent::agent_task_memory::AgentTaskMemory::new(state.pool());
    task_memory
        .save_bot_memory(
            "research-scout",
            "Prefer primary RFC drafts and secret-bot-marker-77.",
            "operator",
        )
        .await
        .unwrap();
    let versions = task_memory.seat_notes("research-scout").await.unwrap();
    assert_eq!(
        versions.first().map(|v| v.text.as_str()),
        Some("Prefer primary RFC drafts and secret-bot-marker-77.")
    );

    // The seat notes are rows: undo saves the previous version again, here none.
    task_memory.undo_bot_memory("research-scout").await.unwrap();
    let versions_after = task_memory.seat_notes("research-scout").await.unwrap();
    assert_eq!(versions_after.first().map(|v| v.text.as_str()), Some(""));
    assert_eq!(versions_after.len(), 2, "{versions_after:?}");
    assert!(
        !home.join("agents/research-scout/MEMORY.md").exists(),
        "seat notes are no longer a file"
    );

    // A bot's private task log never reaches another turn's recall.
    task_memory
        .append_task(
            "research-scout",
            rushdino_agent::agent_task_memory::TaskEntry {
                mission_id: None,
                space_id: None,
                task: "Check RFC",
                outcome: "private-task-token-99",
            },
        )
        .await
        .unwrap();
    let recall = rushdino_agent::recall::memory::MemoryRecall::new(
        rushdino_agent::observations::ObservationStore::new(state.pool()),
    );
    let recall_ctx = rushdino_agent::ToolExecutionContext::default();
    let raw = recall
        .run(
            &recall_ctx,
            json!({ "query": "private-task-token-99", "maxResults": 5 }),
        )
        .await
        .expect("recall run");
    let parsed: Value = serde_json::from_str(&raw).expect("parse recall JSON");
    assert_eq!(
        parsed["memory"],
        json!([]),
        "private per-bot task log leaked: {parsed}"
    );
    assert_eq!(parsed["observations"], json!([]), "{parsed}");

    let _ = std::fs::remove_dir_all(home);
}

#[tokio::test]
async fn runtime_view_reports_full_deduped_tools() {
    let home = std::env::temp_dir().join(format!("rushdino-team-runtime-{}", uuid::Uuid::new_v4()));
    let (app, _state) = create_test_app_with_state(&home).await;

    // Verify new custom peer bots default to unrestricted tools (`NULL`) and expose the full
    // teammate toolset without duplicate entries in `/api/agents/:id/runtime`.
    let (status, created) = send_json(
        &app,
        Method::POST,
        "/api/agents",
        json!({
            "name": "omni-bot",
            "description": "Full tool peer bot",
            "systemPrompt": "You help with everything."
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");

    let (status, peer_runtime) =
        send_json(&app, Method::GET, "/api/agents/omni-bot/runtime", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{peer_runtime}");
    let mut enabled_peer_tools = Vec::new();
    let mut all_peer_tools = Vec::new();
    for section in peer_runtime["toolSections"].as_array().unwrap() {
        for tool in section["tools"].as_array().unwrap() {
            let id = tool["id"].as_str().unwrap().to_owned();
            all_peer_tools.push(id.clone());
            if tool["enabled"].as_bool().unwrap_or(false) {
                enabled_peer_tools.push(id);
            }
        }
    }
    let unique_peer: std::collections::HashSet<&String> = all_peer_tools.iter().collect();
    assert_eq!(
        all_peer_tools.len(),
        unique_peer.len(),
        "duplicate tool entries in peer runtime: {all_peer_tools:?}"
    );
    for expected in [
        "bash",
        "read",
        "web_search",
        "web_fetch",
        "request_user_input",
        "send_user",
        "channel_send",
        "write",
        "edit",
        "glob",
        "grep",
        "background_process",
        "follow_up",
        "manage_bots",
    ] {
        assert!(
            enabled_peer_tools.iter().any(|id| id == expected),
            "peer runtime missing enabled tool `{expected}`: {enabled_peer_tools:?}"
        );
    }
    for scoped in [
        "channel_roles",
        "channel_history",
        "channel_delivery",
        "channel_react",
        "channel_memory",
    ] {
        assert!(
            all_peer_tools.iter().any(|id| id == scoped),
            "{scoped} missing from inventory"
        );
        assert!(
            !enabled_peer_tools.iter().any(|id| id == scoped),
            "{scoped} enabled in a peer desktop chat"
        );
    }
    assert!(!all_peer_tools.iter().any(|id| id == "message"));

    // Shared work tools, with administration only in the Main operator chat.
    let (status, main_runtime) =
        send_json(&app, Method::GET, "/api/agents/main/runtime", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{main_runtime}");
    let mut enabled_main_tools = Vec::new();
    let mut all_main_tools = Vec::new();
    for section in main_runtime["toolSections"].as_array().unwrap() {
        for tool in section["tools"].as_array().unwrap() {
            let id = tool["id"].as_str().unwrap().to_owned();
            all_main_tools.push(id.clone());
            if tool["enabled"].as_bool().unwrap_or(false) {
                enabled_main_tools.push(id);
            }
        }
    }
    let unique_main: std::collections::HashSet<&String> = all_main_tools.iter().collect();
    assert_eq!(
        all_main_tools.len(),
        unique_main.len(),
        "duplicate tool entries in main runtime: {all_main_tools:?}"
    );
    assert!(!all_main_tools.iter().any(|id| id == "message"));
    assert!(enabled_main_tools.iter().any(|id| id == "channel_roles"));
    enabled_main_tools.retain(|id| id != "channel_roles");
    enabled_peer_tools.sort();
    enabled_main_tools.sort();
    assert_eq!(enabled_peer_tools, enabled_main_tools);

    let _ = std::fs::remove_dir_all(home);
}

#[tokio::test]
async fn a_direct_peer_can_create_a_new_role_only_when_the_operator_requests_it() {
    use crate::support::{server::wait_until, text_of, tool_llm::ToolHarness};
    const DISCUSS: &str = "Có nên tạo thêm bot biên tập không?";
    const REQUEST: &str = "Tạo một bot biên tập tên Mai.";
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |config| config.dreaming.scheduled = false).await;
    h.api
        .post(
            "/api/agents",
            json!({"name":"pm","create":true,"greet":false,"rules":"Keep internal notes private."}),
        )
        .await;
    *h.llm.tool_responder.lock().unwrap() = Some(Arc::new(|body| {
        let messages = body["messages"].as_array()?;
        let tools = body["tools"].as_array()?;
        let user = messages.iter().rposition(|m| m["role"] == "user")?;
        let input = text_of(&messages[user]);
        if tools.is_empty() || !(input.contains(REQUEST) || input.contains(DISCUSS)) {
            return None;
        }
        if user + 1 == messages.len() {
            return Some(json!({"tool":"tool_search","args":{"query":"create bot"}}));
        }
        let tool = tools
            .iter()
            .find(|t| t["function"]["name"] == "manage_bots")?;
        let fields = &tool["function"]["parameters"]["properties"];
        let mut actions: Vec<_> = fields["action"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        actions.sort_unstable();
        assert_eq!(actions, ["create", "delete", "get", "update"]);
        assert!(fields.get("reports_to").is_none() && fields.get("agent_ids").is_some());
        if messages[user + 1..]
            .iter()
            .any(|m| m["tool_calls"][0]["function"]["name"] == "manage_bots")
        {
            return None;
        }
        Some(
            json!({"tool":"manage_bots","args":{"action":"create","agent_id":"editor",
            "display_name":"Mai","rules":"Edit drafts and flag factual uncertainties."}}),
        )
    }));
    *h.llm.responder.lock().unwrap() = Some(Arc::new(|body| {
        let messages = body["messages"].as_array()?;
        if !text_of(messages.first()?).contains("BOT_CREATION_AUTHORIZATION_V1") {
            return None;
        }
        assert!(body["tools"].as_array().is_none_or(Vec::is_empty));
        let input = text_of(messages.last()?);
        assert!(!input.contains("Keep internal notes private."));
        let data: Value = serde_json::from_str(&input).unwrap();
        let authorized = data["operator_message"] == REQUEST && data["new_bot"]["name"] == "Mai";
        Some(json!({"authorized":authorized}).to_string())
    }));
    let engine = h.state.engine_opt().unwrap();
    h.api
        .post("/api/agents/pm/assign", json!({"message":DISCUSS}))
        .await;
    wait_until("unauthorized creation rejected", || async {
        h.requests
            .lock()
            .unwrap()
            .iter()
            .any(|body| {
                body["messages"].as_array().is_some_and(|m| {
                    m.iter().any(|msg| {
                        msg["role"] == "tool"
                            && text_of(msg)
                                .contains("not authorized by the current operator message")
                    })
                })
            })
            .then_some(())
    })
    .await;
    assert!(engine.get_agent_template("editor").is_none());
    h.api
        .post("/api/agents/pm/assign", json!({"message":REQUEST}))
        .await;
    let editor = wait_until("new role created", || async {
        engine.get_agent_template("editor")
    })
    .await;
    assert_eq!(editor.display_name.as_deref(), Some("Mai"));
    assert_eq!(
        editor.rules.as_deref(),
        Some("Edit drafts and flag factual uncertainties.")
    );
    h.stop().await;
}

#[tokio::test]
async fn direct_peer_administration_requires_the_exact_operator_request() {
    use crate::support::{server::wait_until, text_of, tool_llm::ToolHarness};
    const UPDATE: &str = "Update dev's rules to review changes.";
    const DISCUSS: &str = "Should we delete dev?";
    const DELETE: &str = "Delete dev.";
    const RULES: &str = "Review changes.";
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |config| config.dreaming.scheduled = false).await;
    for id in ["pm", "dev"] {
        h.api
            .post(
                "/api/agents",
                json!({"name":id,"greet":false,"rules":"Original rules."}),
            )
            .await;
    }
    let pm_id = h.api.get("/api/agents/pm").await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let dev_id = h.api.get("/api/agents/dev").await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let tool_dev_id = dev_id.clone();
    *h.llm.tool_responder.lock().unwrap() = Some(Arc::new(move |body| {
        let messages = body["messages"].as_array()?;
        let tools = body["tools"].as_array()?;
        let user = messages.iter().rposition(|m| m["role"] == "user")?;
        let input = text_of(&messages[user]);
        if tools.is_empty() || ![UPDATE, DISCUSS, DELETE].iter().any(|s| input.contains(s)) {
            return None;
        }
        if user + 1 == messages.len() {
            return Some(json!({"tool":"tool_search","args":{"query":"manage bots"}}));
        }
        if !tools.iter().any(|t| t["function"]["name"] == "manage_bots")
            || messages[user + 1..]
                .iter()
                .any(|m| m["tool_calls"][0]["function"]["name"] == "manage_bots")
        {
            return None;
        }
        let args = if input.contains(UPDATE) {
            json!({"action":"update","agent_id":tool_dev_id,"rules":RULES})
        } else {
            json!({"action":"delete","agent_ids":[tool_dev_id]})
        };
        Some(json!({"tool":"manage_bots","args":args}))
    }));
    *h.llm.responder.lock().unwrap() = Some(Arc::new(move |body| {
        let messages = body["messages"].as_array()?;
        if !text_of(messages.first()?).contains("BOT_ADMIN_AUTHORIZATION_V1") {
            return None;
        }
        assert!(body["tools"].as_array().is_none_or(Vec::is_empty));
        let data: Value = serde_json::from_str(&text_of(messages.last()?)).unwrap();
        assert_eq!(data["actor_id"], pm_id);
        let peers = data["peers"].as_array().unwrap();
        assert!(peers.iter().any(|peer| peer["id"] == pm_id));
        assert!(peers.iter().any(|peer| peer["id"] == dev_id));
        let action = &data["proposed_action"];
        let authorized = match data["operator_message"].as_str().unwrap() {
            UPDATE => {
                *action == json!({"action":"update","agent_ids":[dev_id],"changes":{"rules":RULES}})
            }
            DELETE => *action == json!({"action":"delete","agent_ids":[dev_id]}),
            DISCUSS => {
                assert_eq!(*action, json!({"action":"delete","agent_ids":[dev_id]}));
                false
            }
            _ => false,
        };
        Some(json!({"authorized":authorized}).to_string())
    }));
    let engine = h.state.engine_opt().unwrap();
    h.api
        .post("/api/agents/pm/assign", json!({"message":UPDATE}))
        .await;
    wait_until("peer profile updated", || async {
        engine
            .get_agent_template("dev")
            .filter(|dev| dev.rules.as_deref() == Some(RULES))
    })
    .await;
    assert_eq!(
        engine.get_agent_template("pm").unwrap().rules.as_deref(),
        Some("Original rules.")
    );
    h.api
        .post("/api/agents/pm/assign", json!({"message":DISCUSS}))
        .await;
    wait_until("discussion deletion rejected", || async {
        h.requests
            .lock()
            .unwrap()
            .iter()
            .any(|body| {
                body["messages"].as_array().is_some_and(|messages| {
                    messages
                        .iter()
                        .any(|m| m["role"] == "user" && text_of(m).contains(DISCUSS))
                        && messages.iter().any(|m| {
                            m["role"] == "tool"
                                && text_of(m)
                                    .contains("not authorized by the current operator message")
                        })
                })
            })
            .then_some(())
    })
    .await;
    assert_eq!(
        engine.get_agent_template("dev").unwrap().rules.as_deref(),
        Some(RULES)
    );
    h.api
        .post("/api/agents/pm/assign", json!({"message":DELETE}))
        .await;
    wait_until("peer deleted", || async {
        engine.get_agent_template("dev").is_none().then_some(())
    })
    .await;
    assert!(engine.get_agent_template("pm").is_some());
    assert!(engine.get_agent_template("main").is_some());
    h.stop().await;
}

#[tokio::test]
async fn main_reviews_exact_peers_and_deletes_their_workspaces_and_telegram_binding() {
    use crate::support::{telegram, text_of, tool_llm::ToolHarness};
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |config| config.dreaming.scheduled = false).await;
    let mut bot_ids = std::collections::HashMap::new();
    for id in ["pm", "dev"] {
        let created = h
            .api
            .post(
                "/api/agents",
                json!({"name":id,"displayName":id,"greet":false,
            "description":"private-description", "rules":"private-rules"}),
            )
            .await;
        let uuid = created["id"].as_str().unwrap().to_owned();
        let workspace = home.path().join("agents").join(&uuid);
        bot_ids.insert(id, uuid);
        std::fs::create_dir_all(&workspace).unwrap();
        std::fs::write(workspace.join("file"), "private").unwrap();
    }
    let dev_id = bot_ids["dev"].clone();
    let pm_id = bot_ids["pm"].clone();
    let (_tg, tg_server) = telegram::serve(h.llm.clone()).await;
    h.state
        .set_telegram_api_base_for_tests(&tg_server.base)
        .await;
    let (status, _) = h
        .api
        .call(
            reqwest::Method::PUT,
            "/api/agents/dev/telegram",
            Some(json!({"botToken":telegram::VALID_TOKEN})),
        )
        .await;
    assert!(status.is_success());
    let token_stored = || {
        CredentialsConfig::load_from_path(&home.path().join("credentials.toml"))
            .unwrap()
            .telegram_bot_tokens
            .contains_key(&dev_id)
    };
    assert!(token_stored());
    let engine = h.state.engine_opt().unwrap();
    let pool = h.state.pool();
    sqlx::query("INSERT INTO auto_pause(item_kind,item_id,consecutive_failures,failing_run_ids,paused_reason,paused_at,updated_at) VALUES ('agent',?,3,'[]','auto_paused_failures','now','now')")
        .bind(&dev_id).execute(pool.as_ref()).await.unwrap();

    // Attempt the same deletion on a discussion and on a direct instruction.
    let tool_dev_id = dev_id.clone();
    let tool_pm_id = pm_id.clone();
    *h.llm.tool_responder.lock().unwrap() = Some(Arc::new(move |body| {
        let tools = body["tools"].as_array()?;
        if tools.is_empty() {
            return None;
        }
        let messages = body["messages"].as_array()?;
        let user = messages.iter().rposition(|m| m["role"] == "user")?;
        let request = text_of(&messages[user]);
        if user + 1 == messages.len() {
            return Some(json!({"tool":"tool_search","args":{"query":"manage_bots"}}));
        }
        if !tools.iter().any(|t| t["function"]["name"] == "manage_bots")
            || messages[user + 1..]
                .iter()
                .any(|m| m["tool_calls"][0]["function"]["name"] == "manage_bots")
        {
            return None;
        }
        let args = if request.contains("Resume") {
            json!({"action":"resume","agent_id":tool_dev_id})
        } else {
            json!({"action":"delete","agent_ids":[tool_pm_id,tool_dev_id]})
        };
        Some(json!({"tool":"manage_bots","args":args}))
    }));
    let review_dev_id = dev_id.clone();
    let review_pm_id = pm_id.clone();
    *h.llm.responder.lock().unwrap() = Some(Arc::new(move |body| {
        let messages = body["messages"].as_array()?;
        if !text_of(messages.first()?).contains("BOT_ADMIN_AUTHORIZATION_V1") {
            return None;
        }
        assert!(body["tools"].as_array().is_none_or(Vec::is_empty));
        let input = text_of(messages.last()?);
        assert!(!input.contains("private-"));
        let data: Value = serde_json::from_str(&input).unwrap();
        let approved = match data["operator_message"].as_str().unwrap() {
            "Resume dev." => {
                data["proposed_action"] == json!({"action":"resume","agent_ids":[review_dev_id]})
            }
            "Xóa hết các bot thành viên, giữ Main." => {
                data["proposed_action"]
                    == json!({"action":"delete","agent_ids":[review_pm_id,review_dev_id]})
            }
            _ => false,
        };
        Some(json!({"authorized":approved}).to_string())
    }));
    h.api
        .turn("desktop", "What would deleting everyone do?")
        .await;
    assert!(engine.get_agent_template("dev").is_some());
    assert!(token_stored());
    h.api.turn("desktop", "Resume dev.").await;
    let remaining: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM auto_pause WHERE item_id=?")
        .bind(&dev_id)
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    assert_eq!(remaining, 0);
    h.api
        .turn("desktop", "Xóa hết các bot thành viên, giữ Main.")
        .await;
    assert!(engine.get_agent_template("main").is_some());
    for id in [&dev_id, &pm_id] {
        assert!(engine.get_agent_template(id).is_none());
        assert!(!home.path().join("agents").join(id).exists());
    }
    let linked: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM bot_telegram_connections WHERE agent_id=?")
            .bind(&dev_id)
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(linked, 0);
    assert!(!token_stored());
    let checks = h
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|body| text_of(&body["messages"][0]).contains("BOT_ADMIN_AUTHORIZATION_V1"))
        .count();
    assert_eq!(checks, 3);
    drop(engine);
    h.stop().await;
    let restarted =
        ToolHarness::start(home.path(), |config| config.dreaming.scheduled = false).await;
    assert!(restarted
        .state
        .engine_opt()
        .unwrap()
        .get_agent_template("dev")
        .is_none());
    restarted.stop().await;
}

/// Main splits a card over two bots and ends its turn: each result wakes it, and only the last
/// one is worth a message to the operator. The parts share the card's name and areas, which is
/// no overlap.
#[tokio::test]
async fn a_split_card_reaches_the_operator_as_one_answer() {
    use crate::support::{server::wait_until, tool_llm::ToolHarness};
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |config| config.dreaming.scheduled = false).await;
    let mut bots = Vec::new();
    for name in ["lyrics", "drums"] {
        let bot = h
            .api
            .post(
                "/api/agents",
                json!({"name": name, "systemPrompt": format!("You are {name}."),
                    "inboxEnabled": true, "greet": false, "create": true}),
            )
            .await;
        bots.push(bot["id"].as_str().unwrap().to_owned());
    }
    *h.llm.responder.lock().unwrap() = Some(Arc::new(|request: &Value| {
        let messages = request["messages"].as_array()?;
        let last = crate::support::text_of(messages.last()?);
        last.contains("Incoming team").then(|| {
            if last.contains("Other teammates are still working") {
                "[NO_REPLY]".to_owned()
            } else {
                "The song kit is ready.".to_owned()
            }
        })
    }));
    // The drums take longer than the words.
    let drums = h.llm.pause_request_containing("You are drums.");

    let results = h
        .steps(
            "desktop",
            vec![
                vec![("tool_search", json!({"query": "team_tasks"}))],
                vec![(
                    "team_tasks",
                    json!({"action": "create", "title": "Song kit", "assigned_agent": "main",
                        "status": "in_progress", "areas": ["songs/rain"]}),
                )],
            ],
        )
        .await;
    let card: Value = serde_json::from_str(results[1]["content"].as_str().unwrap()).unwrap();
    let results = h
        .steps(
            "desktop",
            vec![vec![(
                "team_tasks",
                json!({"action": "split", "id": card["id"], "subtasks": [
                    {"title": "Song kit words", "assigned_agent": bots[0]},
                    {"title": "Song kit drums", "assigned_agent": bots[1]}]}),
            )]],
        )
        .await;
    let split: Value = serde_json::from_str(results[0]["content"].as_str().unwrap()).unwrap();
    let part = |n: usize| split["subtasks"][n]["id"].clone();
    h.api
        .post(
            "/api/chat",
            json!({"message": json!({"steps": [[
                {"tool": "team_tasks", "args": {"action": "dispatch", "id": part(0)}},
                {"tool": "team_tasks", "args": {"action": "dispatch", "id": part(1)}},
            ]]}).to_string()}),
        )
        .await;

    let pool = h.state.pool();
    let updates = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM agent_messages m JOIN bots b ON b.id=m.to_agent \
             WHERE b.is_main=1 AND m.state='processed'",
        )
        .fetch_one(pool.as_ref())
        .await
        .unwrap()
    };
    let said = || async {
        sqlx::query_scalar::<_, String>(
            "SELECT content FROM messages WHERE conversation_id='desktop' AND role='assistant' \
             AND (content LIKE '%NO_REPLY%' OR content LIKE '%song kit is ready%')",
        )
        .fetch_all(pool.as_ref())
        .await
        .unwrap()
    };
    wait_until("the first result", || async {
        (updates().await == 1).then_some(())
    })
    .await;
    assert_eq!(said().await, Vec::<String>::new());
    drums.release();
    wait_until("the second result", || async {
        (updates().await == 2).then_some(())
    })
    .await;
    assert_eq!(said().await, ["The song kit is ready."]);

    // Cards that Main makes one by one are its plan just as well.
    let made = h
        .steps(
            "desktop",
            vec![bots
                .iter()
                .zip(["Rain video cover", "Rain video cuts"])
                .map(|(bot, title)| {
                    (
                        "team_tasks",
                        json!({"action": "create", "title": title, "assigned_agent": bot,
                            "areas": ["videos/rain"]}),
                    )
                })
                .collect()],
        )
        .await;
    for card in &made {
        let card: Value = serde_json::from_str(card["content"].as_str().unwrap()).unwrap();
        h.tool(
            "desktop",
            "team_tasks",
            json!({"action": "dispatch", "id": card["id"]}),
        )
        .await;
    }
    let overlaps: i64 = sqlx::query_scalar(
        "SELECT (SELECT COUNT(*) FROM bot_task_notes WHERE body LIKE '%may overlap%') \
              + (SELECT COUNT(*) FROM agent_messages WHERE content LIKE 'Possible overlap%')",
    )
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(overlaps, 0);
    h.stop().await;
}
