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
            "/api/bots",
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
            "INSERT INTO bot_messages (id, from_agent, to_agent, content, read, state, created_at, queue_key) \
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
        "INSERT INTO bot_messages (id, from_agent, to_agent, content, read, state, kind, created_at, queue_key) \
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

    // Verify GET /api/bots exposes all 6 moods.
    let (status, list_body) = send_json(&app, Method::GET, "/api/bots", None).await;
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
            .unwrap_or_else(|| panic!("missing {agent_id} in /api/bots"));
        assert_eq!(item["mood"], expected_mood, "{agent_id} /api/bots: {item}");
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
        "/api/bots/pocket-rex/resume",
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
        "/api/bots",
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
        "/api/routines",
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
        "/api/routines",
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
        "/api/routines",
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
    let (status, listed) = send_json(&app, Method::GET, "/api/routines", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["items"].as_array().unwrap().len(), 1);

    // Backdate next_run_at so heartbeat tick dispatches into AgentMessageStore.
    sqlx::query("UPDATE routines SET next_run_at = '2020-01-01T00:00:00Z' WHERE id = ?")
        .bind(&loop_id)
        .execute(pool.as_ref())
        .await
        .unwrap();
    let dispatched = state.engine().unwrap().tick_agent_loops().await.unwrap();
    assert_eq!(dispatched, 1);

    let messages: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT from_agent, to_agent, content FROM bot_messages WHERE to_agent = ? ORDER BY created_at",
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
    sqlx::query("UPDATE routines SET next_run_at = '2020-01-01T00:00:00Z' WHERE id = ?")
        .bind(&loop_id)
        .execute(pool.as_ref())
        .await
        .unwrap();
    let dispatched_paused = state.engine().unwrap().tick_agent_loops().await.unwrap();
    assert_eq!(dispatched_paused, 0);

    let (paused_run_status, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/routines/{loop_id}/run"),
        Some(json!({})),
    )
    .await;
    assert_eq!(paused_run_status, StatusCode::LOCKED);

    // Resume scout -> manual run succeeds and dispatches a 2nd message.
    let (status, _) = send_json(
        &app,
        Method::POST,
        "/api/bots/scout/resume",
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (run_status, run_body) = send_json(
        &app,
        Method::POST,
        &format!("/api/routines/{loop_id}/run"),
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
        &format!("/api/routines/{loop_id}"),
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
        &format!("/api/routines/{loop_id}"),
        None,
    )
    .await;
    assert_eq!(del_status, StatusCode::OK);
    let (_, after_del) = send_json(&app, Method::GET, "/api/routines", None).await;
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
        "/api/bots",
        "/api/bots/scout/runtime",
        "/api/routines",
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
        "/api/bots",
        Some(json!({
            "name": "Projects Manager",
            "systemPrompt": "Always coordinate deliverables cleanly.",
            "create": true
        })),
    )
    .await;
    assert_eq!(
        create_status,
        StatusCode::OK,
        "offline POST /api/bots returned {created}"
    );
    assert!(uuid::Uuid::parse_str(created["id"].as_str().unwrap()).is_ok());
    assert_eq!(created["slug"], "projects-manager");
    assert_eq!(created["name"], "Projects Manager");
    assert_eq!(
        created["systemPrompt"],
        "Always coordinate deliverables cleanly."
    );
    assert!(created.get("rules").is_none());
    assert!(created.get("teamRole").is_none());

    let (agents_status, agents_body) = send_json(&app, Method::GET, "/api/bots", None).await;
    assert_eq!(agents_status, StatusCode::OK);
    assert!(agents_body["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["slug"] == "scout"));

    // The starter catalog is gone; `catalog` now reads as a bot id that does not exist.
    let (cat_status, _) = send_json(&app, Method::GET, "/api/bots/catalog", None).await;
    assert_eq!(cat_status, StatusCode::NOT_FOUND);
    let (install_status, _) =
        send_json(&app, Method::POST, "/api/bots/catalog/scout/install", None).await;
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
        "/api/bots",
        Some(json!({"name":"scout", "greet":false})),
    )
    .await;
    let (_, main) = send_json(&app, Method::GET, "/api/bots/main", None).await;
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
        "INSERT INTO bot_messages (id, from_agent, to_agent, content, kind, state, created_at) \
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

    let _ = std::fs::remove_dir_all(&home);
}
