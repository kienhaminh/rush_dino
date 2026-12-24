use std::{path::Path, sync::Arc};

use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
};
use rushdino_agent::safety::{AutoPause, ItemKind};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    init, AppConfig, CredentialsConfig,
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
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("{mock}/v1")),
    }];
    config.chat_model_choice = Some(crate::support::chat_on("offline-openai", "gpt-6.1-terra"));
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
async fn live_roster_and_progress_derive_all_six_working_moods() {
    let home = std::env::temp_dir().join(format!("rushdino-moods-it-{}", uuid::Uuid::new_v4()));
    let (app, state) = create_test_app(&home).await;
    let pool = state.pool();

    // Create 6 teammates so all 6 working moods are observable simultaneously.
    let mut ids = std::collections::HashMap::new();
    for (name, desc) in [
        ("scout", "Research specialist"),
        ("pocket-rex", "Tactical helper"),
        ("forge", "Code builder"),
        ("scribe", "Doc writer"),
        ("warden", "Security auditor"),
        ("archivist", "Keeps quiet archives"),
    ] {
        let (status, body) = send_json(
            &app,
            Method::POST,
            "/api/agents",
            json_body(json!({
                "name": name,
                "greet": false,
                "description": desc,
                "systemPrompt": format!("You are {name}."),
                "create": true
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{name}: {body}");
        ids.insert(name, body["id"].as_str().unwrap().to_owned());
    }
    let forge = &ids["forge"];
    let scout = &ids["scout"];
    let scribe = &ids["scribe"];
    let archivist = &ids["archivist"];
    let warden = &ids["warden"];
    let pocket_rex = &ids["pocket-rex"];

    // 1. focused: forge has a running run with active_tool = 'write' and 2 pending inbox messages.
    sqlx::query(
        "INSERT INTO runtime_runs (id, kind, state, session_id, conversation_id, title, provider, model, active_tool, created_at, updated_at) \
         VALUES ('run-forge', 'assistant', 'running', ?1, ?1, 'Writing integration tests', 'openai', 'gpt-6.1-terra', 'write', '2026-11-25T01:00:00Z', '2026-11-25T01:00:00Z')",
    )
    .bind(format!("inbox-{forge}@desktop"))
    .execute(pool.as_ref())
    .await
    .unwrap();
    for idx in 1..=2 {
        sqlx::query(
            "INSERT INTO agent_messages (id, from_agent, to_agent, content, read, state, created_at, queue_key) \
             VALUES (?, 'operator', ?2, 'pending task', 0, 'pending', '2026-11-25T01:00:00Z', ?2)",
        )
        .bind(format!("forge-msg-{idx}"))
        .bind(forge)
        .execute(pool.as_ref())
        .await
        .unwrap();
    }

    // 2. researching: scout has a running run with active_tool = 'web_search'.
    sqlx::query(
        "INSERT INTO runtime_runs (id, kind, state, session_id, conversation_id, title, provider, model, active_tool, created_at, updated_at) \
         VALUES ('run-scout', 'assistant', 'running', ?1, ?1, 'Searching primary docs', 'openai', 'gpt-6.1-terra', 'web_search', '2026-11-25T01:00:00Z', '2026-11-25T01:00:00Z')",
    )
    .bind(scout)
    .execute(pool.as_ref())
    .await
    .unwrap();

    // 3. collaborating: scribe sent a pending peer review_request to archivist, who can take it
    // (a recipient waiting on the operator, like warden below, would not keep scribe busy).
    sqlx::query(
        "INSERT INTO agent_messages (id, from_agent, to_agent, content, read, state, kind, created_at, queue_key) \
         VALUES ('collab-msg', ?1, ?2, 'Review release notes draft', 0, 'pending', 'review_request', '2026-11-25T01:00:00Z', ?2)",
    )
    .bind(scribe)
    .bind(archivist)
    .execute(pool.as_ref())
    .await
    .unwrap();

    // 4. waiting_approval: warden has a live pending input request linked to an awaiting_input run.
    sqlx::query(
        "INSERT INTO runtime_runs (id, kind, state, session_id, conversation_id, title, provider, model, created_at, updated_at) \
         VALUES ('run-warden', 'assistant', 'awaiting_input', ?1, ?1, 'Warden approval check', 'openai', 'gpt-6.1-terra', '2026-11-25T01:00:00Z', '2026-11-25T01:00:00Z')",
    )
    .bind(format!("inbox-{warden}@desktop"))
    .execute(pool.as_ref())
    .await
    .unwrap();
    let warden_gate = state.input_gate.clone();
    let warden_conversation = format!("inbox-{warden}@desktop");
    let warden_waiter = tokio::spawn(async move {
        let res = warden_gate
            .request_input_as(
                "req-warden".to_owned(),
                &warden_conversation,
                &warden_conversation,
                Some("run-warden"),
                rushdino_agent::InputRequestPayload {
                    spec: rushdino_agent::InputRequestSpec {
                        version: 1,
                        columns: 1,
                        kind: rushdino_agent::InputRequestKind::Question,
                        title: "Warden asks for clarification".to_owned(),
                        description: None,
                        submit_label: None,
                        cancel_label: None,
                        fields: vec![rushdino_agent::InputFieldSpec {
                            name: "answer".to_owned(),
                            label: "Answer".to_owned(),
                            description: None,
                            field_type: rushdino_agent::InputFieldType::Text,
                            required: true,
                            placeholder: None,
                            default_value: None,
                            min: None,
                            max: None,
                            min_length: None,
                            max_length: None,
                            options: vec![],
                            section: None,
                            visible_when: None,
                        }],
                        sections: vec![],
                    },
                },
            )
            .await;
        if let Err(err) = res {
            panic!("warden input request failed: {err}");
        }
    });
    for _ in 0..200 {
        if state.input_gate.has_pending("req-warden") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert!(
        state.input_gate.has_pending("req-warden"),
        "req-warden did not register in input_gate"
    );

    // 5. blocked: pocket-rex is auto-paused after failures.
    AutoPause::new(pool.as_ref().clone(), 1)
        .record_failure(ItemKind::Agent, pocket_rex, "fail-0")
        .await
        .unwrap();

    // Verify GET /api/agents exposes all 6 moods.
    let (status, list_body) = send_json(&app, Method::GET, "/api/agents", None).await;
    assert_eq!(status, StatusCode::OK);
    let list_items = list_body["items"].as_array().unwrap();

    for (agent_id, expected_mood, expected_pending, expected_task) in [
        ("archivist", "idle", 1, None),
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
            0,
            Some("Warden asks for clarification"),
        ),
        ("pocket-rex", "blocked", 0, Some("auto_paused_failures")),
    ] {
        let item = list_items
            .iter()
            .find(|a| a["slug"] == agent_id)
            .unwrap_or_else(|| panic!("missing {agent_id} in /api/agents"));
        assert_eq!(
            item["mood"], expected_mood,
            "{agent_id} /api/agents: {item}"
        );
        assert_eq!(item["pendingInboxCount"], expected_pending, "{agent_id}");
        if let Some(task) = expected_task {
            assert_eq!(item["activeTask"], task, "{agent_id}");
        }
    }
    warden_waiter.abort();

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

    let (status, scout) = send_json(
        &app,
        Method::POST,
        "/api/agents",
        Some(json!({
            "name": "scout",
            "greet": false,
            "description": "Research specialist",
            "systemPrompt": "You are Scout.",
            "inboxEnabled": true,
            "create": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let scout_id = scout["id"].as_str().unwrap();

    // Validation rejects missing schedule or conflicting schedules.
    let (bad_status, _) = send_json(
        &app,
        Method::POST,
        "/api/agent-loops",
        Some(json!({
            "agentId": scout_id,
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
            "agentId": scout_id,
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
            "agentId": scout_id,
            "name": "Release tracker",
            "prompt": "Check upstream release notes.",
            "intervalSecs": 1200,
            "modelTier": "fast"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let loop_id = created["id"].as_str().unwrap().to_owned();
    assert_eq!(created["agentId"], scout_id);
    assert_eq!(created["enabled"], true);
    assert_eq!(created["intervalSecs"], 1200);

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
        "SELECT from_agent, to_agent, content FROM agent_messages WHERE to_agent = ? ORDER BY created_at",
    )
    .bind(scout_id)
    .fetch_all(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].0, "loop");
    assert!(messages[0].2.contains("Check upstream release notes."));

    // Pause scout via auto_pause -> due tick skips & manual run returns 423 LOCKED.
    AutoPause::new(pool.as_ref().clone(), 1)
        .record_failure(ItemKind::Agent, scout_id, "fail-0")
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
    assert_eq!(run_body["message"]["to_agent"], scout_id);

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
    let mut config = AppConfig::load_from_path(&config_path).expect("load config");
    // A Codex or Claude CLI installed on the machine would connect a provider on its own.
    config.local_clis.discover_system_paths = false;
    config.save_to_path(&config_path).expect("save config");
    let credentials = CredentialsConfig::default();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&home.join("data.db"))
            .await
            .expect("init pool"),
    );

    let (app, state) = rushdino_server::build_app_with_state(
        Arc::new(config),
        Arc::new(credentials),
        config_path,
        credentials_path,
        pool.clone(),
    )
    .await
    .expect("build app without provider");
    assert!(state.engine_opt().is_none());
    let app = crate::support::signed::sign_as_operator(app, state.hmac_secret_for_tests().to_vec());

    let manager = rushdino_agent::AgentManager::with_pool(pool, home.join("agents"));
    let scout = rushdino_agent::persist_teammate_async(
        &manager,
        rushdino_agent::PersistTeammateInput {
            name: "scout".to_owned(),
            description: Some("Research specialist".to_owned()),
            system_prompt: Some("You are Scout.".to_owned()),
            create: true,
            ..Default::default()
        },
    )
    .await
    .expect("save offline bot");
    uuid::Uuid::parse_str(&scout.id).expect("offline bots have UUIDs");

    for uri in [
        "/api/agents",
        "/api/agents/scout/runtime",
        "/api/agent-loops",
        "/api/team-activity",
        "/api/skills",
        "/api/runs",
        "/api/background-runs",
        "/api/conversations/desktop/updates",
    ] {
        let (status, body) = send_json(&app, Method::GET, uri, None).await;
        assert_eq!(status, StatusCode::OK, "GET {uri} returned {body}");
    }

    let (create_status, created) = send_json(
        &app,
        Method::POST,
        "/api/agents",
        Some(json!({
            "name": "Projects Manager",
            "rules": "Always coordinate deliverables cleanly.",
            "create": true
        })),
    )
    .await;
    assert_eq!(
        create_status,
        StatusCode::OK,
        "offline POST /api/agents returned {created}"
    );
    assert!(uuid::Uuid::parse_str(created["id"].as_str().unwrap()).is_ok());
    assert_eq!(created["slug"], "projects-manager");
    assert_eq!(created["name"], "Projects Manager");
    assert_eq!(created["rules"], "Always coordinate deliverables cleanly.");

    let (agents_status, agents_body) = send_json(&app, Method::GET, "/api/agents", None).await;
    assert_eq!(agents_status, StatusCode::OK);
    assert!(agents_body["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["slug"] == "scout"));

    // The starter catalog is gone; `catalog` now reads as a bot id that does not exist.
    let (cat_status, _) = send_json(&app, Method::GET, "/api/agents/catalog", None).await;
    assert_eq!(cat_status, StatusCode::NOT_FOUND);
    let (install_status, _) = send_json(
        &app,
        Method::POST,
        "/api/agents/catalog/scout/install",
        None,
    )
    .await;
    assert_eq!(install_status, StatusCode::NOT_FOUND);

    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn attention_inbox_and_budget_config_patch_work_end_to_end() {
    let home = std::env::temp_dir().join(format!(
        "rushdino-attention-budget-{}",
        uuid::Uuid::new_v4()
    ));
    let (app, state) = create_test_app(&home).await;

    let (_, scout) = send_json(
        &app,
        Method::POST,
        "/api/agents",
        Some(json!({"name":"scout", "greet":false})),
    )
    .await;
    let (_, main) = send_json(&app, Method::GET, "/api/agents/main", None).await;
    let scout_id = scout["id"].as_str().unwrap();
    let main_id = main["id"].as_str().unwrap();
    // Seed a paused bot, a blocker message, and a daily spend budget alert.
    let auto_pause = state.runtime.safety().auto_pause.clone();
    auto_pause.set_threshold(1);
    auto_pause
        .record_failure(ItemKind::Agent, scout_id, "run-1")
        .await
        .unwrap();

    sqlx::query(
        "INSERT INTO agent_messages (id, from_agent, to_agent, content, kind, state, created_at) \
         VALUES ('msg-blk-1', ?1, ?2, 'Missing API token', 'blocker', 'pending', ?3)",
    )
    .bind(scout_id)
    .bind(main_id)
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(state.pool().as_ref())
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO service_usage (service, operation, estimated_cost_usd, created_at) \
         VALUES ('tinyfish', 'search', 0.90, ?1)",
    )
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(state.pool().as_ref())
    .await
    .unwrap();

    // Negative budget must be rejected.
    let (bad_status, _bad) = send_json(
        &app,
        Method::PATCH,
        "/api/config",
        Some(json!({ "limits": { "daily_budget_usd": -1.0 } })),
    )
    .await;
    assert_eq!(bad_status, StatusCode::BAD_REQUEST);

    // Valid daily/weekly spend budget updates live Safety config.
    let (patch_status, patched) = send_json(
        &app,
        Method::PATCH,
        "/api/config",
        Some(json!({
            "limits": {
                "daily_budget_usd": 1.0,
                "weekly_budget_usd": 5.0,
                "allow_over_budget": true
            }
        })),
    )
    .await;
    assert_eq!(patch_status, StatusCode::OK, "{patched}");
    assert_eq!(patched["limits"]["daily_budget_usd"], 1.0);
    assert_eq!(patched["limits"]["weekly_budget_usd"], 5.0);
    assert_eq!(patched["limits"]["allow_over_budget"], true);

    let (att_status, att_body) = send_json(&app, Method::GET, "/api/attention", None).await;
    assert_eq!(att_status, StatusCode::OK, "{att_body}");
    assert_eq!(att_body["summary"]["paused"], 1);
    assert_eq!(att_body["summary"]["blockers"], 0);
    assert_eq!(att_body["summary"]["questions"], 0);
    assert_eq!(att_body["summary"]["total"], 2);
    assert_eq!(att_body["summary"]["budgetAlerts"], 1);
    assert!(att_body["budget"]["warning"].as_bool().unwrap());

    let pool = state.pool();
    sqlx::query(
        "INSERT INTO bot_tasks (id,title,status,assigned_agent,created_by,created_at,updated_at)
         VALUES ('card','Release','needs_you',?1,?1,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",
    )
    .bind(scout_id)
    .execute(pool.as_ref())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO task_waits (task_id,owner,waiting_for,reason,state,created_at)
         VALUES ('card',?1,'operator','Which date?','overdue',CURRENT_TIMESTAMP)",
    )
    .bind(scout_id)
    .execute(pool.as_ref())
    .await
    .unwrap();
    let (_, attention) = send_json(&app, Method::GET, "/api/attention", None).await;
    assert_eq!(attention["summary"]["questions"], 1);
    assert!(attention["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == "task-wait:card" && item["detail"] == "Which date?"));

    sqlx::query(
        "INSERT INTO bot_task_notes (id,task_id,author,body,kind,mentions_json,created_at)
         VALUES ('ask','card',?1,'@operator which date?','comment','[\"operator\"]',CURRENT_TIMESTAMP)",
    ).bind(scout_id).execute(pool.as_ref()).await.unwrap();
    let (_, attention) = send_json(&app, Method::GET, "/api/attention", None).await;
    assert_eq!(attention["summary"]["questions"], 1);
    assert!(attention["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == "task-comment:ask"));

    sqlx::query(
        "INSERT INTO bot_task_notes (id,task_id,author,body,kind,created_at)
         VALUES ('answer','card','operator','Tomorrow','comment',CURRENT_TIMESTAMP)",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    let (_, attention) = send_json(&app, Method::GET, "/api/attention", None).await;
    assert_eq!(attention["summary"]["questions"], 0);

    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn kanban_completed_delete_preserves_reopened_tasks() {
    let home = std::env::temp_dir().join(format!("rushdino-board-delete-{}", uuid::Uuid::new_v4()));
    let (app, _state) = create_test_app(&home).await;
    let (status, created) = send_json(
        &app,
        Method::POST,
        "/api/tasks",
        Some(json!({"title": "Check release", "status": "done"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let task = format!("/api/tasks/{}", created["id"].as_str().unwrap());
    let completed = format!("{task}/completed");
    let (status, reopened) = send_json(
        &app,
        Method::PATCH,
        &task,
        Some(json!({"status": "review"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reopened}");
    let (status, error) = send_json(&app, Method::DELETE, &completed, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    let (status, current) = send_json(&app, Method::GET, &task, None).await;
    assert_eq!(status, StatusCode::OK, "{current}");
    assert_eq!(current["status"], "in_progress");

    let (status, done) =
        send_json(&app, Method::PATCH, &task, Some(json!({"status": "done"}))).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    let (status, deleted) = send_json(&app, Method::DELETE, &completed, None).await;
    assert_eq!(status, StatusCode::OK, "{deleted}");
    assert_eq!(deleted["deleted"], true);
    let (status, error) = send_json(&app, Method::DELETE, &completed, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{error}");
    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn kanban_board_tasks_resolve_group_and_file_origins() {
    let home = std::env::temp_dir().join(format!("rushdino-board-origin-{}", uuid::Uuid::new_v4()));
    let (app, state) = create_test_app(&home).await;
    let pool = state.pool();
    sqlx::raw_sql(
        "INSERT INTO spaces(id,name,path) VALUES ('s1','Research','/research'),('s2','Docs','/docs');
         INSERT INTO space_files(id,space_id,path,conversation_id,mission_id)
           VALUES ('file1','s2','notes.md','conversation','mission');
         INSERT INTO group_chats(id,title,lead,space_id,created_at,updated_at)
           VALUES ('g1','Planning','main','s1',datetime('now'),datetime('now'));",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    let (_, task) = send_json(
        &app,
        Method::POST,
        "/api/tasks",
        Some(json!({"title":"Plan"})),
    )
    .await;
    let id = task["id"].as_str().unwrap();
    let path = format!("/api/tasks/{id}");
    sqlx::query("UPDATE bot_tasks SET origin_group_id='g1' WHERE id=?")
        .bind(id)
        .execute(pool.as_ref())
        .await
        .unwrap();
    let (_, detail) = send_json(&app, Method::GET, &path, None).await;
    assert_eq!(detail["originGroupId"], "g1");
    assert_eq!(detail["groupName"], "Planning");
    assert_eq!(detail["spaceId"], "s1");
    assert_eq!(detail["spaceName"], "Research");

    let (_, patched) = send_json(
        &app,
        Method::PATCH,
        &path,
        Some(json!({"labels":["space-file:deleted","space-file:file1"]})),
    )
    .await;
    let (_, plain) = send_json(
        &app,
        Method::POST,
        "/api/tasks",
        Some(json!({"title":"Other"})),
    )
    .await;
    let (_, list) = send_json(&app, Method::GET, "/api/tasks", None).await;
    let cards = list["items"].as_array().unwrap();
    let listed = cards.iter().find(|card| card["id"] == id).unwrap();
    for card in [&patched, listed] {
        assert_eq!(card["groupName"], "Planning");
        assert_eq!(card["spaceId"], "s2");
        assert_eq!(card["spaceName"], "Docs");
    }
    let other = cards.iter().find(|card| card["id"] == plain["id"]).unwrap();
    assert!(other.get("spaceId").is_none());
    assert!(other.get("originGroupId").is_none());
    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn kanban_board_tasks_crud_and_dispatch_work_end_to_end() {
    let home = std::env::temp_dir().join(format!("rushdino-board-tasks-{}", uuid::Uuid::new_v4()));
    let (app, state) = create_test_app(&home).await;

    let (_, main) = send_json(&app, Method::GET, "/api/agents/main", None).await;
    let (_, scout) = send_json(
        &app,
        Method::POST,
        "/api/agents",
        Some(json!({"name":"scout", "greet":false})),
    )
    .await;
    let main_id = main["id"].as_str().unwrap();
    let scout_id = scout["id"].as_str().unwrap();
    let (create_status, created) = send_json(
        &app,
        Method::POST,
        "/api/tasks",
        Some(json!({
            "title": "Verify release notes",
            "description": "Summarize latest commits",
            "priority": "high",
            "assignedAgent": "main",
            "labels": ["docs"]
        })),
    )
    .await;
    assert_eq!(create_status, StatusCode::OK, "{created}");
    let task_id = created["id"].as_str().unwrap().to_owned();
    assert_eq!(created["status"], "todo");
    assert_eq!(created["assignedAgent"], main_id);

    let (list_status, listed) = send_json(&app, Method::GET, "/api/tasks", None).await;
    assert_eq!(list_status, StatusCode::OK, "{listed}");
    assert_eq!(listed["items"].as_array().unwrap().len(), 1);

    let (patch_status, patched) = send_json(
        &app,
        Method::PATCH,
        &format!("/api/tasks/{task_id}"),
        Some(json!({ "status": "review" })),
    )
    .await;
    assert_eq!(patch_status, StatusCode::OK, "{patched}");
    assert_eq!(patched["status"], "in_progress");

    let (disp_status, dispatched) = send_json(
        &app,
        Method::POST,
        &format!("/api/tasks/{task_id}/dispatch"),
        Some(json!({})),
    )
    .await;
    assert_eq!(disp_status, StatusCode::OK, "{dispatched}");
    assert_eq!(dispatched["task"]["status"], "in_progress");
    assert!(dispatched["messageId"].as_str().is_some());

    let (msg_count, from_agent): (i64, String) =
        sqlx::query_as("SELECT COUNT(*), MAX(from_agent) FROM agent_messages WHERE id = ?1")
            .bind(dispatched["messageId"].as_str().unwrap())
            .fetch_one(state.pool().as_ref())
            .await
            .unwrap();
    assert_eq!(msg_count, 1);
    assert_eq!(from_agent, "system:board");

    let (del_status, deleted) =
        send_json(&app, Method::DELETE, &format!("/api/tasks/{task_id}"), None).await;
    assert_eq!(del_status, StatusCode::OK, "{deleted}");
    assert_eq!(deleted["deleted"], true);

    // Caller tokens are rejected on /api/tasks; peer bots manage board tasks via in-process team_tasks.
    let denied_res = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/tasks")
                .header("content-type", "application/json")
                .header(
                    "x-rushdino-caller-token",
                    "rdct_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                )
                .body(Body::from(
                    json!({ "title": "Unauthorized", "assignedAgent": "main" }).to_string(),
                ))
                .expect("build bot request"),
        )
        .await
        .expect("send bot request");
    assert_eq!(denied_res.status(), StatusCode::UNAUTHORIZED);

    let engine = state.engine().expect("engine");
    let team_tasks = engine
        .tool_registry()
        .get("team_tasks")
        .expect("team_tasks");
    let ctx = rushdino_agent::runtime_context::ToolExecutionContext {
        actor_id: scout_id.to_owned(),
        conversation_id: Some("inbox-scout@desktop".to_owned()),
        run_id: Some("run-board-1".to_owned()),
        ..Default::default()
    };
    let bot_created_raw = team_tasks
        .execute_with_context(
            &ctx,
            json!({
                "action": "create",
                "title": "Peer bot self-created task"
            }),
        )
        .await
        .expect("team_tasks create");
    let bot_created: Value = serde_json::from_str(&bot_created_raw).expect("created json");
    assert_eq!(bot_created["created_by"], scout_id);
    // A bot's new task lands on its own board; it cannot write onto a board above it.
    assert_eq!(bot_created["assigned_agent"], scout_id);
    let upward = team_tasks
        .execute_with_context(
            &ctx,
            json!({
                "action": "create",
                "title": "For Dino",
                "assigned_agent": "main"
            }),
        )
        .await;
    assert!(upward.is_err(), "{upward:?}");
    let bot_task_id = bot_created["id"].as_str().unwrap().to_owned();
    // The first time it is asked what it checked.
    let done = json!({"action": "update", "id": bot_task_id, "status": "done"});
    let asked = team_tasks.execute_with_context(&ctx, done.clone()).await;
    assert!(asked.unwrap_err().to_string().contains("verify-work"));
    let bot_patched_raw = team_tasks
        .execute_with_context(&ctx, done)
        .await
        .expect("team_tasks update");
    let bot_patched: Value = serde_json::from_str(&bot_patched_raw).expect("patched json");
    assert_eq!(bot_patched["status"], "completed");
    let bot_deleted_raw = team_tasks
        .execute_with_context(
            &ctx,
            json!({
                "action": "delete",
                "id": bot_task_id
            }),
        )
        .await
        .expect("team_tasks delete");
    let bot_deleted: Value = serde_json::from_str(&bot_deleted_raw).expect("deleted json");
    assert_eq!(bot_deleted["deleted"], true);

    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn owner_can_inspect_waits_and_revoke_temporary_board_access() {
    let home = tempfile::tempdir().unwrap();
    let (app, state) = create_test_app(home.path()).await;
    let mut bots = vec![];
    for name in ["planner", "editor"] {
        let (_, bot) = send_json(
            &app,
            Method::POST,
            "/api/agents",
            Some(json!({"name":name,"greet":false,"create":true})),
        )
        .await;
        bots.push(bot["id"].as_str().unwrap().to_owned());
    }
    let (_, task) = send_json(
        &app,
        Method::POST,
        "/api/tasks",
        Some(json!({"assignedAgent":bots[0],"status":"in_progress","title":"Brief"})),
    )
    .await;
    let id = task["id"].as_str().unwrap();
    let engine = state.engine().unwrap();
    let tool = engine.tool_registry().get("team_tasks").unwrap();
    let ctx = |i: usize| rushdino_agent::runtime_context::ToolExecutionContext {
        actor_id: bots[i].clone(),
        ..Default::default()
    };
    let read = json!({"action":"get","id":id});
    assert!(tool
        .execute_with_context(&ctx(1), read.clone())
        .await
        .is_err());
    let grants = "/api/tasks/board-grants";
    let (status,grant)=send_json(&app,Method::POST,grants,Some(json!({"delegate":bots[1],"board":bots[0],"scope":"read","expiresAt":(chrono::Utc::now()+chrono::Duration::hours(1)).to_rfc3339()}))).await;
    assert_eq!(status, StatusCode::OK, "{grant}");
    let (_, listed) = send_json(&app, Method::GET, grants, None).await;
    assert_eq!(listed["items"][0]["id"], grant["id"]);
    assert!(tool
        .execute_with_context(&ctx(1), read.clone())
        .await
        .is_ok());
    assert!(tool
        .execute_with_context(&ctx(1), json!({"action":"update","id":id,"status":"done"}))
        .await
        .is_err());
    let (status, _) = send_json(
        &app,
        Method::DELETE,
        &format!("{grants}/{}", grant["id"].as_str().unwrap()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(tool.execute_with_context(&ctx(1), read).await.is_err());
    tool.execute_with_context(
        &ctx(0),
        json!({"action":"wait_for","id":id,"agent_id":"operator","note":"Confirm brief"}),
    )
    .await
    .unwrap();
    let (_, list) = send_json(&app, Method::GET, "/api/tasks", None).await;
    let (_, detail) = send_json(&app, Method::GET, &format!("/api/tasks/{id}"), None).await;
    assert_eq!(detail["wait"]["waitingFor"], "operator");
    assert_eq!(list["items"][0]["wait"], detail["wait"]);
    assert_eq!(detail["status"], "needs_you");
    let (_, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/tasks/{id}/notes"),
        Some(json!({"body":"Confirmed"})),
    )
    .await;
    let marked: bool =
        sqlx::query_scalar("SELECT note_id IS NOT NULL FROM task_waits WHERE task_id=?")
            .bind(id)
            .fetch_one(state.pool().as_ref())
            .await
            .unwrap();
    assert!(marked);
    let (_, after) = send_json(&app, Method::GET, &format!("/api/tasks/{id}"), None).await;
    assert_eq!(after["wait"]["answered"], true);
    assert_ne!(after["wait"]["state"], "cancelled");
}

#[tokio::test]
async fn kanban_evidence_and_policy_require_valid_inputs() {
    let home = tempfile::tempdir().unwrap();
    let (app, _state) = create_test_app(home.path()).await;
    let (_, created) = send_json(
        &app,
        Method::POST,
        "/api/tasks",
        Some(json!({"title":"Ship"})),
    )
    .await;
    let path = format!("/api/tasks/{}", created["id"].as_str().unwrap());
    let url = "https://github.com/example/repo/pull/123";
    for (method, suffix, payload) in [
        (Method::POST, "evidence", json!({"url":url})),
        (Method::PUT, "keep", json!({"keep":true})),
    ] {
        let (status, res) =
            send_json(&app, method, &format!("{path}/{suffix}"), Some(payload)).await;
        assert_eq!(status, StatusCode::OK, "{res}");
    }
    let (_, card) = send_json(&app, Method::GET, &path, None).await;
    assert_eq!(card["keep"], true);
    assert_eq!(card["evidence"], json!([url]));
    let (status,_)=send_json(&app,Method::POST,&format!("{path}/pull-request/merge"),Some(json!({"url":"https://github.com/example/repo/pull/999","sha":"a".repeat(40),"method":"merge","base":"main"}))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, policy) = send_json(&app, Method::GET, "/api/tasks/retention", None).await;
    assert_eq!(
        policy,
        json!({"archiveDays":7,"trimDays":90,"deleteDays":180})
    );
    let (status, _) = send_json(
        &app,
        Method::PUT,
        "/api/tasks/retention",
        Some(json!({"archiveDays":10,"trimDays":5,"deleteDays":180})),
    )
    .await;
    assert!(!status.is_success());
}
