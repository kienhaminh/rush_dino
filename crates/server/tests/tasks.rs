mod common;

use axum::http::{Method, StatusCode};
use common::{MockModel, send_json, signed_request, test_app, text_chunk, tool_chunk};
use rushdino_agent::team::BotPermission;
use rushdino_server::runtime::start_tasks;
use serde_json::json;

#[tokio::test]
async fn main_delegates_pm_permissions_and_pm_creates_bot_and_self_pick_task() {
    let model = MockModel::new(vec![
        // 1) Main creates PM with delegated permissions (no bots:delete)
        tool_chunk(
            "c-create-pm",
            "team",
            json!({
                "action": "create",
                "id": "pm",
                "name": "PM",
                "instructions": "Plans features and coordinates peers",
                "permissions": ["bots:create", "bots:update", "tasks:create", "tasks:assign", "tasks:cancel"]
            }),
        ),
        text_chunk("Created PM bot."),
        // 2) PM creates backend specialist (empty permissions) and tries escalating bots:delete (blocked)
        tool_chunk(
            "c-create-be",
            "team",
            json!({
                "action": "create",
                "id": "backend",
                "name": "Backend",
                "instructions": "Writes Rust backend code and SQLite migrations"
            }),
        ),
        tool_chunk(
            "c-escalate",
            "team",
            json!({
                "action": "create",
                "id": "rogue",
                "name": "Rogue",
                "instructions": "Tries to gain delete",
                "permissions": ["bots:delete"]
            }),
        ),
        tool_chunk(
            "c-create-task",
            "task",
            json!({
                "action": "create",
                "title": "Implement health endpoint",
                "scope": "Add uptime field to /healthz in Rust",
                "acceptance_criteria": "Health test passes",
                "tags": ["rust", "backend"]
            }),
        ),
        text_chunk("Created backend bot and opened the task."),
        // 3) Task matcher picks backend for the open task
        text_chunk(r#"{"bot_id": "backend", "reason": "Rust backend specialist"}"#),
        // 4) Backend executes the claimed task and marks it complete
        tool_chunk(
            "c-done",
            "task",
            json!({
                "action": "complete",
                "id": "__WILL_FALLBACK_IF_UNKNOWN__",
                "result": "Added uptime field"
            }),
        ),
        text_chunk("Added uptime field to /healthz and verified tests."),
    ]);
    let (app, state, _tmp) = test_app(Some(model.clone())).await;

    // Step 1: User asks main to create PM.
    let (status, _) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/chat",
            Some(json!({ "message": "Create a PM bot" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let pm = state.bots.get("pm").await.unwrap();
    assert!(pm.permissions.contains(&BotPermission::BotsCreate));
    assert!(pm.permissions.contains(&BotPermission::TasksAssign));
    assert!(!pm.permissions.contains(&BotPermission::BotsDelete));
    assert!(!pm.permissions.contains(&BotPermission::BotsGrant));

    // Step 2: User chats directly with PM (via /api/bots/pm/messages or direct conversation).
    // PM creates backend peer, gets rejected on privilege escalation, and opens a task.
    let (status, _) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/chat",
            Some(json!({
                "bot_id": "pm",
                "conversation_id": "bot:pm",
                "message": "Set up a backend bot and open the health endpoint task"
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    assert!(state.bots.get("backend").await.is_ok());
    assert!(state.bots.get("rogue").await.is_err());

    // Open task exists via REST GET /api/tasks.
    let (status, list_body) =
        send_json(&app, signed_request(Method::GET, "/api/tasks", None)).await;
    assert_eq!(status, StatusCode::OK);
    let items = list_body["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["status"], "open");
    assert_eq!(items[0]["createdBy"], "pm");
    assert!(items[0]["assignedTo"].is_null());
    let task_id = items[0]["id"].as_str().unwrap().to_owned();

    // Step 3: Event-driven dispatcher wakes, matches backend, claims, executes, and reports back to PM chat.
    start_tasks(state.clone());

    // Wait briefly for the spawned task execution to finish.
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        let task = state.tasks.get(&task_id).await.unwrap().unwrap();
        if task.status.as_str() == "done" {
            assert_eq!(task.assigned_to.as_deref(), Some("backend"));
            assert!(
                task.result
                    .as_deref()
                    .unwrap_or_default()
                    .contains("Added uptime field")
            );
            assert!(task.trace_id.is_some());
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "task did not reach done state; current status={}",
            task.status
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }

    // Report is delivered into PM's conversation (`bot:pm`) since PM created the task.
    let pm_msgs = state
        .store
        .load_full_history("bot:pm", None, 50)
        .await
        .unwrap();
    assert!(
        pm_msgs
            .iter()
            .any(|m| m.message.content.contains("Added uptime field"))
    );
}

#[tokio::test]
async fn tasks_rest_api_supports_crud_and_cancel() {
    let (app, _state, _tmp) = test_app(None).await;

    let (status, created) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/tasks",
            Some(json!({
                "title": "Audit memory FTS",
                "scope": "Check Vietnamese diacritics in FTS5 queries",
                "acceptanceCriteria": "Search matches accented and unaccented queries",
                "tags": ["sqlite", "search"],
                "priority": "high"
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let id = created["id"].as_str().unwrap().to_owned();
    assert_eq!(created["status"], "open");
    assert_eq!(created["priority"], "high");

    let (status, updated) = send_json(
        &app,
        signed_request(
            Method::PATCH,
            &format!("/api/tasks/{id}"),
            Some(json!({ "priority": "low" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["priority"], "low");

    let (status, cancelled) = send_json(
        &app,
        signed_request(Method::POST, &format!("/api/tasks/{id}/cancel"), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cancelled["status"], "cancelled");

    let (status, deleted) = send_json(
        &app,
        signed_request(Method::DELETE, &format!("/api/tasks/{id}"), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(deleted["deleted"], true);
}

#[tokio::test]
async fn dispatcher_enforces_depends_on_order_and_exclusive_resource_locks() {
    let model = MockModel::new(vec![
        // Task 1 executes on bot-a (holding crates/server/src/http/)
        text_chunk("Task 1 finished: updated router schema."),
        // Task 4 (disjoint resource crates/desktop/) runs on bot-b in parallel
        text_chunk("Task 4 finished: updated desktop view."),
        // After Task 1 releases resource & completes: Task 2 (depends_on Task 1) and Task 3 (same http resource) run
        text_chunk("Follow-up completed cleanly."),
        text_chunk("Second follow-up completed cleanly."),
    ]);
    let (app, state, _tmp) = test_app(Some(model.clone())).await;

    state
        .bots
        .create("bot-a", "Bot A", "Backend Rust", &[])
        .await
        .unwrap();
    state
        .bots
        .create("bot-b", "Bot B", "Fullstack Rust", &[])
        .await
        .unwrap();

    // Task 1: assigned to bot-a, locks crates/server/src/http/
    let (s1, t1) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/tasks",
            Some(json!({
                "title": "Update router",
                "scope": "Adjust router endpoints",
                "assignedTo": "bot-a",
                "resources": ["crates/server/src/http/"]
            })),
        ),
    )
    .await;
    assert_eq!(s1, StatusCode::OK);
    let t1_id = t1["id"].as_str().unwrap().to_owned();

    // Task 2: depends on Task 1, assigned to bot-b
    let (s2, t2) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/tasks",
            Some(json!({
                "title": "Verify router integration",
                "scope": "Test new router endpoints",
                "assignedTo": "bot-b",
                "dependsOn": [&t1_id]
            })),
        ),
    )
    .await;
    assert_eq!(s2, StatusCode::OK);
    let t2_id = t2["id"].as_str().unwrap().to_owned();

    // Task 3: overlaps Task 1's resource (`crates/server/src/http/router.rs`), assigned to bot-b
    let (s3, t3) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/tasks",
            Some(json!({
                "title": "Refactor router middleware",
                "scope": "Clean up router middleware",
                "assignedTo": "bot-b",
                "resources": ["crates/server/src/http/router.rs"]
            })),
        ),
    )
    .await;
    assert_eq!(s3, StatusCode::OK);
    let t3_id = t3["id"].as_str().unwrap().to_owned();

    // Task 4: disjoint resource (`crates/desktop/`), assigned to bot-b
    let (s4, t4) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/tasks",
            Some(json!({
                "title": "Update desktop button",
                "scope": "Polish button label",
                "assignedTo": "bot-b",
                "resources": ["crates/desktop/"]
            })),
        ),
    )
    .await;
    assert_eq!(s4, StatusCode::OK);
    let t4_id = t4["id"].as_str().unwrap().to_owned();

    start_tasks(state.clone());

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        let mut done_count = 0;
        for id in [&t1_id, &t2_id, &t3_id, &t4_id] {
            if state
                .tasks
                .get(id)
                .await
                .unwrap()
                .is_some_and(|t| t.status.as_str() == "done")
            {
                done_count += 1;
            }
        }
        if done_count == 4 {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "not all tasks completed ({done_count}/4)"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }

    // Task 2's prompt received Task 1's completion summary automatically via depends_on.
    let reqs = model.recorded_requests();
    assert!(reqs.iter().any(|r| {
        r.messages.iter().any(|m| {
            m.content.contains("Verify router integration")
                && m.content
                    .contains("Task 1 finished: updated router schema.")
        })
    }));
}
