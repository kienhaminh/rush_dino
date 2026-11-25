use std::{path::Path, sync::Arc};

use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
};
use rushdino_agent::safety::{AutoPause, ItemKind};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    db, init, AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use tower::util::ServiceExt;

async fn create_test_app(home: &Path) -> (axum::Router, rushdino_server::AppState) {
    init::ensure_rushdino_dir_at(home).expect("create rushdino home");

    let config_path = home.join("config.toml");
    let credentials_path = home.join("credentials.toml");

    let mut config = AppConfig::load_from_path(&config_path).expect("load default config");
    let mock = crate::support::signed::serve(axum::Router::new().merge(
        crate::support::responses_mock::routes(axum::routing::post(
            |axum::Json(_body): axum::Json<Value>| async {
                let chunk = json!({"choices":[{"index":0,"delta":{"content":"Done."},"finish_reason":"stop"}]});
                format!("data: {chunk}\n\ndata: [DONE]\n\n")
            },
        )),
    ))
    .await;
    config.profiles = vec![ProviderProfile {
        id: "offline-openai".to_owned(),
        name: "OpenAI test mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{mock}/v1")),
    }];
    config.chat_model_choice = Some(crate::support::chat_on("offline-openai", "gpt-6.1-terra"));
    config.save_to_path(&config_path).expect("save config");

    let mut credentials = CredentialsConfig::default();
    credentials.profiles.insert(
        "offline-openai".to_owned(),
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

async fn send_json(
    app: &axum::Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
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
        serde_json::from_slice(&payload)
            .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&payload) })),
    )
}

#[tokio::test]
async fn fresh_home_starts_empty_and_starter_catalog_is_opt_in_only() {
    let home = std::env::temp_dir().join(format!("rushdino-catalog-it-{}", uuid::Uuid::new_v4()));
    let (app, _state) = create_test_app(&home).await;

    let (status, agents) = send_json(&app, Method::GET, "/api/agents", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(agents["items"].as_array().unwrap().len(), 0);

    let (status, catalog) = send_json(&app, Method::GET, "/api/agents/catalog", None).await;
    assert_eq!(status, StatusCode::OK);
    let items = catalog["items"].as_array().unwrap();
    let ids: Vec<&str> = items.iter().map(|i| i["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["scout", "pocket-rex", "forge", "scribe", "warden"]);
    for item in items {
        assert_eq!(item["installed"], false);
        assert_eq!(item["inboxEnabled"], true);
        assert!(item["owns"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(item["antiJobs"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(item["proofRequirements"]
            .as_str()
            .is_some_and(|s| !s.is_empty()));
    }

    // Listing the catalog never auto-installs teammates.
    let (_, agents_after_browse) = send_json(&app, Method::GET, "/api/agents", None).await;
    assert_eq!(agents_after_browse["items"].as_array().unwrap().len(), 0);

    // Explicit install creates the teammate and marks it installed in catalog.
    let (status, installed) = send_json(
        &app,
        Method::POST,
        "/api/agents/catalog/scout/install",
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{installed}");
    assert_eq!(installed["id"], "scout");
    assert_eq!(installed["mood"], "idle");
    assert_eq!(installed["inboxEnabled"], true);
    assert_eq!(installed["oversight"], "hand_over");

    // Duplicate install is refused with 409 Conflict.
    let (dup_status, _) = send_json(
        &app,
        Method::POST,
        "/api/agents/catalog/scout/install",
        Some(json!({})),
    )
    .await;
    assert_eq!(dup_status, StatusCode::CONFLICT);

    // Unknown template returns 404 NotFound.
    let (missing_status, _) = send_json(
        &app,
        Method::POST,
        "/api/agents/catalog/unknown/install",
        Some(json!({})),
    )
    .await;
    assert_eq!(missing_status, StatusCode::NOT_FOUND);

    let (_, catalog_after) = send_json(&app, Method::GET, "/api/agents/catalog", None).await;
    let scout_entry = catalog_after["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == "scout")
        .unwrap();
    assert_eq!(scout_entry["installed"], true);

    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn live_roster_and_progress_derive_all_six_working_moods() {
    let home = std::env::temp_dir().join(format!("rushdino-moods-it-{}", uuid::Uuid::new_v4()));
    let (app, state) = create_test_app(&home).await;
    let pool = state.pool();

    // Install all 5 catalog specialists plus a 6th idle teammate so all 6 moods are observable simultaneously.
    for id in ["scout", "pocket-rex", "forge", "scribe", "warden"] {
        let (status, body) = send_json(
            &app,
            Method::POST,
            &format!("/api/agents/catalog/{id}/install"),
            Some(json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{id}: {body}");
    }
    let (status, body) = send_json(
        &app,
        Method::POST,
        "/api/agents",
        json_body(json!({
            "name": "archivist",
            "description": "Keeps quiet archives",
            "systemPrompt": "You archive notes.",
            "create": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // 1. focused: forge has a running run with active_tool = 'write' and 2 pending inbox messages.
    sqlx::query(
        "INSERT INTO runtime_runs (id, kind, state, session_id, conversation_id, title, provider, model, active_tool, created_at, updated_at) \
         VALUES ('run-forge', 'assistant', 'running', 'inbox-forge@desktop', 'inbox-forge@desktop', 'Writing integration tests', 'openai', 'gpt-6.1-terra', 'write', '2026-11-25T01:00:00Z', '2026-11-25T01:00:00Z')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    for idx in 1..=2 {
        sqlx::query(
            "INSERT INTO agent_messages (id, from_agent, to_agent, content, read, state, created_at, queue_key) \
             VALUES (?, 'operator', 'forge', 'pending task', 0, 'pending', '2026-11-25T01:00:00Z', 'forge')",
        )
        .bind(format!("forge-msg-{idx}"))
        .execute(pool.as_ref())
        .await
        .unwrap();
    }

    // 2. researching: scout has a running run with active_tool = 'web_search'.
    sqlx::query(
        "INSERT INTO runtime_runs (id, kind, state, session_id, conversation_id, title, provider, model, active_tool, created_at, updated_at) \
         VALUES ('run-scout', 'assistant', 'running', 'scout', 'scout', 'Searching primary docs', 'openai', 'gpt-6.1-terra', 'web_search', '2026-11-25T01:00:00Z', '2026-11-25T01:00:00Z')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();

    // 3. collaborating: scribe sent a pending peer review_request to archivist (or active message).
    sqlx::query(
        "INSERT INTO agent_messages (id, from_agent, to_agent, content, read, state, kind, created_at, queue_key) \
         VALUES ('collab-msg', 'scribe', 'warden', 'Review release notes draft', 0, 'pending', 'review_request', '2026-11-25T01:00:00Z', 'warden')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();

    // 4. waiting_approval: warden has a pending approval_requests row linked to an awaiting_approval run.
    sqlx::query(
        "INSERT INTO runtime_runs (id, kind, state, session_id, conversation_id, title, provider, model, created_at, updated_at) \
         VALUES ('run-warden', 'assistant', 'awaiting_approval', 'desktop', 'desktop', 'Warden approval check', 'openai', 'gpt-6.1-terra', '2026-11-25T01:00:00Z', '2026-11-25T01:00:00Z')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    let req_json = json!({
        "requestId": "req-warden",
        "sessionId": "desktop",
        "conversationId": "desktop",
        "runId": "run-warden",
        "payload": {
            "spec": {
                "version": 1,
                "columns": 1,
                "kind": "question",
                "title": "Warden wants to run a risky command",
                "fields": []
            }
        },
        "createdAt": "2026-11-25T01:00:00Z"
    });
    sqlx::query(
        "INSERT INTO approval_requests (request_id, run_id, request_json, checkpoint_json, call_path, state) \
         VALUES ('req-warden', 'run-warden', ?, '{}', '', 'pending')",
    )
    .bind(req_json.to_string())
    .execute(pool.as_ref())
    .await
    .unwrap();

    // 5. blocked: pocket-rex is auto-paused after failures.
    AutoPause::new(pool.as_ref().clone(), 1)
        .record_failure(ItemKind::Agent, "pocket-rex", "fail-0")
        .await
        .unwrap();

    // Verify GET /api/agents and GET /api/agents/progress both expose the 6 moods.
    let (status, list_body) = send_json(&app, Method::GET, "/api/agents", None).await;
    assert_eq!(status, StatusCode::OK);
    let list_items = list_body["items"].as_array().unwrap();

    let (status, progress_body) = send_json(&app, Method::GET, "/api/agents/progress", None).await;
    assert_eq!(status, StatusCode::OK);
    let lanes = progress_body["lanes"].as_array().unwrap();

    for (agent_id, expected_mood, expected_pending, expected_task) in [
        ("archivist", "idle", 0, None),
        ("forge", "focused", 2, Some("Writing integration tests")),
        ("scout", "researching", 0, Some("Searching primary docs")),
        (
            "scribe",
            "collaborating",
            0,
            Some("Review release notes draft"),
        ),
        (
            "warden",
            "waiting_approval",
            1,
            Some("Warden wants to run a risky command"),
        ),
        ("pocket-rex", "blocked", 0, Some("auto_paused_failures")),
    ] {
        let item = list_items
            .iter()
            .find(|a| a["id"] == agent_id)
            .unwrap_or_else(|| panic!("missing {agent_id} in /api/agents"));
        assert_eq!(
            item["mood"], expected_mood,
            "{agent_id} /api/agents: {item}"
        );
        assert_eq!(item["pendingInboxCount"], expected_pending, "{agent_id}");
        if let Some(task) = expected_task {
            assert_eq!(item["activeTask"], task, "{agent_id}");
        }

        let lane = lanes
            .iter()
            .find(|l| l["agentId"] == agent_id)
            .unwrap_or_else(|| panic!("missing {agent_id} in /api/agents/progress"));
        assert_eq!(
            lane["mood"], expected_mood,
            "{agent_id} /api/agents/progress: {lane}"
        );
        assert_eq!(lane["pendingInboxCount"], expected_pending, "{agent_id}");
    }

    // Resuming pocket-rex clears blocked -> idle.
    let (status, resumed) = send_json(
        &app,
        Method::POST,
        "/api/agents/pocket-rex/resume",
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resumed}");
    assert_eq!(resumed["mood"], "idle");

    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn recurring_agent_loops_crud_dispatch_and_respect_auto_pause() {
    let home = std::env::temp_dir().join(format!("rushdino-loops-it-{}", uuid::Uuid::new_v4()));
    let (app, state) = create_test_app(&home).await;
    let pool = state.pool();

    let (status, _) = send_json(
        &app,
        Method::POST,
        "/api/agents/catalog/scout/install",
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Validation rejects missing schedule or conflicting schedules.
    let (bad_status, _) = send_json(
        &app,
        Method::POST,
        "/api/agent-loops",
        Some(json!({
            "agentId": "scout",
            "name": "Invalid loop",
            "prompt": "Check news"
        })),
    )
    .await;
    assert_eq!(bad_status, StatusCode::BAD_REQUEST);

    let (both_status, _) = send_json(
        &app,
        Method::POST,
        "/api/agent-loops",
        Some(json!({
            "agentId": "scout",
            "name": "Invalid loop",
            "prompt": "Check news",
            "intervalSecs": 60,
            "cronExpr": "0 * * * *"
        })),
    )
    .await;
    assert_eq!(both_status, StatusCode::BAD_REQUEST);

    // Create a valid interval loop.
    let (status, created) = send_json(
        &app,
        Method::POST,
        "/api/agent-loops",
        Some(json!({
            "agentId": "scout",
            "name": "Release tracker",
            "prompt": "Check upstream release notes.",
            "intervalSecs": 120,
            "modelTier": "fast"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let loop_id = created["id"].as_str().unwrap().to_owned();
    assert_eq!(created["agentId"], "scout");
    assert_eq!(created["enabled"], true);
    assert_eq!(created["intervalSecs"], 120);

    // List loops.
    let (status, listed) = send_json(&app, Method::GET, "/api/agent-loops", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["items"].as_array().unwrap().len(), 1);

    // Backdate next_run_at so heartbeat tick dispatches into AgentMessageStore.
    sqlx::query("UPDATE agent_loops SET next_run_at = '2020-01-01T00:00:00Z' WHERE id = ?")
        .bind(&loop_id)
        .execute(pool.as_ref())
        .await
        .unwrap();
    let dispatched = state.engine().unwrap().tick_agent_loops().await.unwrap();
    assert_eq!(dispatched, 1);

    let messages: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT from_agent, to_agent, content FROM agent_messages WHERE to_agent = 'scout' ORDER BY created_at",
    )
    .fetch_all(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].0, "loop");
    assert!(messages[0].2.contains("Check upstream release notes."));

    // Pause scout via auto_pause -> due tick skips & manual run returns 423 LOCKED.
    AutoPause::new(pool.as_ref().clone(), 1)
        .record_failure(ItemKind::Agent, "scout", "fail-0")
        .await
        .unwrap();
    sqlx::query("UPDATE agent_loops SET next_run_at = '2020-01-01T00:00:00Z' WHERE id = ?")
        .bind(&loop_id)
        .execute(pool.as_ref())
        .await
        .unwrap();
    let dispatched_paused = state.engine().unwrap().tick_agent_loops().await.unwrap();
    assert_eq!(dispatched_paused, 0);

    let (paused_run_status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/agent-loops/{loop_id}/run"),
        Some(json!({})),
    )
    .await;
    assert_eq!(paused_run_status, StatusCode::LOCKED);

    // Resume scout -> manual run succeeds and dispatches a 2nd message.
    let (status, _) = send_json(
        &app,
        Method::POST,
        "/api/agents/scout/resume",
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (run_status, run_body) = send_json(
        &app,
        Method::POST,
        &format!("/api/agent-loops/{loop_id}/run"),
        Some(json!({})),
    )
    .await;
    assert_eq!(run_status, StatusCode::OK, "{run_body}");
    assert_eq!(run_body["loop"]["lastStatus"], "dispatched");
    assert_eq!(run_body["message"]["to_agent"], "scout");

    // PATCH to switch to cronExpr and disable.
    let (patch_status, patched) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/agent-loops/{loop_id}"),
        Some(json!({
            "intervalSecs": null,
            "cronExpr": "15 * * * *",
            "enabled": false
        })),
    )
    .await;
    assert_eq!(patch_status, StatusCode::OK, "{patched}");
    assert_eq!(patched["cronExpr"], "15 * * * *");
    assert!(patched.get("intervalSecs").is_none());
    assert_eq!(patched["enabled"], false);

    // DELETE loop.
    let (del_status, _) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/agent-loops/{loop_id}"),
        None,
    )
    .await;
    assert_eq!(del_status, StatusCode::OK);
    let (_, after_del) = send_json(&app, Method::GET, "/api/agent-loops", None).await;
    assert_eq!(after_del["items"].as_array().unwrap().len(), 0);

    let _ = std::fs::remove_dir_all(&home);
}

fn json_body(v: Value) -> Option<Value> {
    Some(v)
}

#[tokio::test]
async fn disconnected_provider_allows_read_routes() {
    let home = tempfile::tempdir().unwrap().keep();
    init::ensure_rushdino_dir_at(&home).expect("create rushdino home");
    let config_path = home.join("config.toml");
    let credentials_path = home.join("credentials.toml");
    let config = AppConfig::load_from_path(&config_path).expect("load config");
    let credentials = CredentialsConfig::default();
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
    .expect("build app without provider");
    assert!(state.engine_opt().is_none());
    let app = crate::support::signed::sign_as_operator(app, state.hmac_auth.secret.clone());

    for uri in [
        "/api/agents",
        "/api/agents/catalog",
        "/api/agent-loops",
        "/api/team-activity",
        "/api/runs",
        "/api/background-runs",
        "/api/conversations/desktop/updates",
    ] {
        let (status, body) = send_json(&app, Method::GET, uri, None).await;
        assert_eq!(status, StatusCode::OK, "GET {uri} returned {body}");
    }

    let (install_status, installed) = send_json(
        &app,
        Method::POST,
        "/api/agents/catalog/scout/install",
        Some(json!({})),
    )
    .await;
    assert_eq!(install_status, StatusCode::OK, "{installed}");
    assert_eq!(installed["id"], "scout");

    let (agents_status, agents_body) = send_json(&app, Method::GET, "/api/agents", None).await;
    assert_eq!(agents_status, StatusCode::OK);
    assert!(agents_body["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == "scout"));

    let _ = std::fs::remove_dir_all(&home);
}
