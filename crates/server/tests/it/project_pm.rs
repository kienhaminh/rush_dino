//! Project Main coordinator lifecycle contracts over signed HTTP and a recorded LLM.
//!
//! Failure modes covered here:
//! - a new Project allocates a fixed PM instead of a Project-scoped Main session;
//! - a desktop request with projectId loses coordinator attribution;
//! - a Project request creates a user conversation instead of staying in Main;
//! - coordinator output is missing, delivered more than once, or lost on restart;
//! - Project Activity and usage omit the coordinator run.
//! - an interrupted tool round replays a completed write or loses its pending input;
//! - one PM awaiting input blocks another Project or its own subsequent requests.
//! - a PM result interleaves with Main's tool round and invalidates its next model request.
use crate::support::tool_llm::ToolHarness;

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

use crate::support::project_evidence::{nonempty_string, wait_for_project_results, Evidence};

type ChildRunRow = (
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
);
type DelegationSpanRow = (String, String, Option<String>, Option<String>, String);

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn new_projects_use_isolated_main_coordinator_sessions_without_pms() {
    let mut evidence = Evidence::new("project_main_sessions", "project_pm::");
    let home = tempfile::tempdir().expect("disposable home");
    let h = ToolHarness::start(home.path(), |_| {}).await;

    let (alpha, alpha_session) = h.create_project("Alpha Sessions").await;
    let (beta, beta_session) = h.create_project("Beta Sessions").await;
    assert_ne!(alpha_session, beta_session);
    assert!(alpha_session.starts_with("project-main-"));
    assert!(beta_session.starts_with("project-main-"));

    let assignments: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM project_pm WHERE project_id IN (?, ?)")
            .bind(&alpha)
            .bind(&beta)
            .fetch_one(h.state.pool().as_ref())
            .await
            .expect("no new fixed PM assignments");
    evidence.record("project.no_pm_assignments", json!(assignments));
    assert_eq!(assignments, 0);

    for (project_id, marker) in [
        (&alpha, "alpha-only-session-history"),
        (&beta, "beta-only-session-history"),
    ] {
        let run = h
            .api
            .post(
                "/api/runs",
                json!({
                    "message": marker,
                    "conversationId": "desktop",
                    "projectId": project_id
                }),
            )
            .await;
        let run_id = nonempty_string(&run, "id");
        let completed = h
            .api
            .get(&format!(
                "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
            ))
            .await;
        evidence.record(&format!("request.{marker}"), completed.clone());
        assert_eq!(completed["state"], "completed", "{completed}");
    }

    let bindings: Vec<(String, Option<String>)> =
        sqlx::query_as("SELECT id, project_id FROM conversations WHERE id IN (?, ?) ORDER BY id")
            .bind(&alpha_session)
            .bind(&beta_session)
            .fetch_all(h.state.pool().as_ref())
            .await
            .expect("Project-scoped Main conversations");
    evidence.record("project.main_sessions", json!(bindings));
    assert_eq!(bindings.len(), 2);
    assert!(bindings
        .iter()
        .any(|(id, project)| id == &alpha_session && project.as_deref() == Some(&alpha)));
    assert!(bindings
        .iter()
        .any(|(id, project)| id == &beta_session && project.as_deref() == Some(&beta)));

    let alpha_messages: Vec<String> =
        sqlx::query_scalar("SELECT content FROM messages WHERE conversation_id=? AND role='user'")
            .bind(alpha_session)
            .fetch_all(h.state.pool().as_ref())
            .await
            .expect("Alpha coordinator transcript");
    let beta_messages: Vec<String> =
        sqlx::query_scalar("SELECT content FROM messages WHERE conversation_id=? AND role='user'")
            .bind(beta_session)
            .fetch_all(h.state.pool().as_ref())
            .await
            .expect("Beta coordinator transcript");
    assert!(alpha_messages
        .iter()
        .any(|message| message.contains("alpha-only-session-history")));
    assert!(!alpha_messages
        .iter()
        .any(|message| message.contains("beta-only-session-history")));
    assert!(beta_messages
        .iter()
        .any(|message| message.contains("beta-only-session-history")));
    assert!(!beta_messages
        .iter()
        .any(|message| message.contains("alpha-only-session-history")));

    evidence.snapshot(h.state.pool().as_ref()).await;
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn project_lifecycle_and_request_delivery_are_durable() {
    let mut evidence = Evidence::new("lifecycle", "project_pm::");
    let home = tempfile::tempdir().expect("disposable home");
    let h = ToolHarness::start(home.path(), |config| {
        config.profiles[0].default_model = "recorded".into();
    })
    .await;

    let (status, created) = h
        .api
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({"name": "Alpha"})),
        )
        .await;
    evidence.record(
        "project.create",
        json!({"status": status.as_u16(), "body": created}),
    );
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let project_id = nonempty_string(&created, "id");
    assert!(created.get("pmAgentId").is_none_or(Value::is_null));
    let project_main_session = format!("project-main-{project_id}");
    let assignments: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM project_pm WHERE project_id=?")
        .bind(&project_id)
        .fetch_one(h.state.pool().as_ref())
        .await
        .expect("new Projects do not assign a PM");
    assert_eq!(assignments, 0);
    evidence.record("project.no_fixed_pm", json!({"assignments": assignments}));

    let (status, removed_route) = h
        .api
        .call(
            Method::POST,
            &format!("/api/projects/{project_id}/pm"),
            Some(json!({})),
        )
        .await;
    evidence.record(
        "project.removed_pm_route",
        json!({"status": status.as_u16(), "body": removed_route}),
    );
    assert_eq!(status, StatusCode::NOT_FOUND, "{removed_route}");

    let listed = h.api.get("/api/projects").await;
    evidence.record("projects.list", listed.clone());
    let summary = listed["items"]
        .as_array()
        .expect("project summaries")
        .iter()
        .find(|item| item["id"] == project_id)
        .expect("created Project in list");
    assert!(
        summary.get("pmAgentId").is_none_or(Value::is_null),
        "{summary}"
    );

    let detail = h.api.get(&format!("/api/projects/{project_id}")).await;
    evidence.record("project.detail", detail.clone());
    assert!(
        detail["project"]
            .get("pmAgentId")
            .is_none_or(Value::is_null),
        "{detail}"
    );

    let conversations_before = h.api.get("/api/conversations").await;
    let user_ids_before: Vec<String> = conversations_before["items"]
        .as_array()
        .expect("conversation list")
        .iter()
        .filter(|item| item["kind"] == "user")
        .map(|item| item["id"].as_str().unwrap().to_owned())
        .collect();
    let request_text = "Build the Alpha search screen";
    let (status, run) = h
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({
                "message": request_text,
                "conversationId": "desktop",
                "projectId": project_id,
                "profileId": "recorded",
                "model": "recorded",
                "thinkingMode": "low"
            })),
        )
        .await;
    evidence.record(
        "project.request",
        json!({"status": status.as_u16(), "body": run}),
    );
    assert!(status.is_success(), "{run}");
    let run_id = run["id"].as_str().expect("PM run id").to_owned();
    let persisted_choice: (String, Option<String>, String, Option<String>) = sqlx::query_as(
        "SELECT r.model,r.fallback_profile_id,q.model_selection,q.thinking_level FROM runtime_runs r \
         JOIN project_requests q ON q.run_id=r.id WHERE r.id=?",
    )
    .bind(&run_id)
    .fetch_one(h.state.pool().as_ref())
    .await
    .expect("Project model choice persisted with the queued request");
    evidence.record("project.model_choice", json!(persisted_choice));
    assert_eq!(persisted_choice.0, "recorded");
    assert_eq!(persisted_choice.1.as_deref(), Some("recorded"));
    assert_eq!(persisted_choice.2, "manual");
    assert_eq!(persisted_choice.3.as_deref(), Some("low"));
    let completed = h
        .api
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    evidence.record("project.request.completed", completed.clone());
    assert_eq!(completed["state"], "completed", "{completed}");
    let manual_wire_request = h.requests.lock().unwrap().iter().any(|request| {
        request["model"] == "recorded"
            && request["messages"].as_array().is_some_and(|messages| {
                messages.iter().any(|message| {
                    message["content"]
                        .as_str()
                        .is_some_and(|content| content.contains(request_text))
                })
            })
    });
    evidence.record("project.manual_model_wire", json!(manual_wire_request));
    assert!(
        manual_wire_request,
        "manual profile/model/thinking override did not reach the provider request"
    );
    let result_text = completed["outputText"]
        .as_str()
        .filter(|text| !text.trim().is_empty())
        .expect("PM result text")
        .to_owned();

    let ws_text = "Refresh the Alpha search screen";
    let ws_reply = h
        .api
        .turn_with(
            "desktop",
            ws_text,
            json!({"project_id": project_id, "profile_id": "recorded"}),
        )
        .await;
    evidence.record("project.request.websocket", ws_reply.clone());
    assert_eq!(ws_reply["type"], "assistant_message", "{ws_reply}");
    let ws_run_id = ws_reply["run_id"]
        .as_str()
        .expect("WebSocket PM run")
        .to_owned();
    let ws_choice: (Option<String>, String, Option<String>) = sqlx::query_as(
        "SELECT r.fallback_profile_id,q.model_selection,q.thinking_level FROM runtime_runs r \
         JOIN project_requests q ON q.run_id=r.id WHERE r.id=?",
    )
    .bind(&ws_run_id)
    .fetch_one(h.state.pool().as_ref())
    .await
    .expect("WebSocket Project model choice persisted");
    assert_eq!(ws_choice.0.as_deref(), Some("recorded"));
    assert_eq!(ws_choice.1, "auto");
    assert!(ws_choice.2.is_none());
    let ws_completed = h
        .api
        .get(&format!(
            "/api/runs/{ws_run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    evidence.record("project.request.websocket.completed", ws_completed.clone());
    assert_eq!(ws_completed["state"], "completed", "{ws_completed}");
    let ws_model: String = sqlx::query_scalar("SELECT model FROM runtime_runs WHERE id=?")
        .bind(&ws_run_id)
        .fetch_one(h.state.pool().as_ref())
        .await
        .expect("automatic model resolved for the WebSocket Project request");
    let auto_wire_request = h.requests.lock().unwrap().iter().any(|request| {
        request["model"] == ws_model
            && request["messages"].as_array().is_some_and(|messages| {
                messages.iter().any(|message| {
                    message["content"]
                        .as_str()
                        .is_some_and(|content| content.contains(ws_text))
                })
            })
    });
    evidence.record(
        "project.auto_model_wire",
        json!({"resolvedModel": ws_model, "sent": auto_wire_request}),
    );
    assert!(
        auto_wire_request,
        "automatic model did not reach the provider request"
    );

    // Result synthesis may add runs asynchronously; count admitted requests.
    let project_runs_before_invalid_origin: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM project_requests q JOIN runtime_run_projects p ON p.run_id=q.run_id WHERE p.project_id=?")
            .bind(&project_id)
            .fetch_one(h.state.pool().as_ref())
            .await
            .expect("Project runs before channel-boundary request");
    let (status, wrong_origin) = h
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({
                "message": "This request must stay on Main",
                "conversationId": project_main_session,
                "projectId": project_id
            })),
        )
        .await;
    evidence.record(
        "project.request.non_main_origin",
        json!({"status": status.as_u16(), "body": wrong_origin}),
    );
    assert_eq!(status, StatusCode::BAD_REQUEST, "{wrong_origin}");
    let project_runs_after_invalid_origin: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM project_requests q JOIN runtime_run_projects p ON p.run_id=q.run_id WHERE p.project_id=?")
            .bind(&project_id)
            .fetch_one(h.state.pool().as_ref())
            .await
            .expect("Project runs after rejected channel-boundary request");
    assert_eq!(
        project_runs_after_invalid_origin,
        project_runs_before_invalid_origin
    );

    let main = wait_for_project_results(&h.api, &[run_id.clone(), ws_run_id.clone()]).await;
    evidence.record("main.after_request", main.clone());
    let matching_user_messages = main["messages"]
        .as_array()
        .expect("Main message history")
        .iter()
        .filter(|message| message["role"] == "user" && message["content"] == request_text)
        .count();
    let scoped_user = main["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|message| message["id"] == format!("project-user-{run_id}"))
        .expect("Project request in Main history");
    assert_eq!(scoped_user["projectId"], project_id, "{scoped_user}");
    let matching_results = main["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| {
            message["id"] == format!("project-result-{run_id}")
                && message["role"] == "assistant"
                && message["content"]
                    .as_str()
                    .is_some_and(|content| content == "[]")
        })
        .count();
    let result_message = main["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|message| message["id"] == format!("project-result-{run_id}"))
        .expect("terminal PM result in Main history");
    assert_eq!(result_message["projectId"], project_id, "{result_message}");
    let matching_ws_user_messages = main["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["role"] == "user" && message["content"] == ws_text)
        .count();
    let ws_user_message = main["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|message| message["id"] == format!("project-user-{ws_run_id}"))
        .expect("WebSocket Project request in Main history");
    assert_eq!(
        ws_user_message["projectId"], project_id,
        "{ws_user_message}"
    );
    assert_eq!(matching_user_messages, 1, "{main}");
    assert_eq!(matching_ws_user_messages, 1, "{main}");
    assert_eq!(
        matching_results, 1,
        "PM result was not delivered exactly once: {main}"
    );
    let matching_ws_results = main["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| {
            message["id"] == format!("project-result-{ws_run_id}")
                && message["role"] == "assistant"
                && message["content"]
                    .as_str()
                    .is_some_and(|content| content == "[]")
        })
        .count();
    assert_eq!(matching_ws_results, 1, "{main}");
    let ws_result_message = main["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|message| message["id"] == format!("project-result-{ws_run_id}"))
        .expect("WebSocket PM result in Main history");
    assert_eq!(
        ws_result_message["projectId"], project_id,
        "{ws_result_message}"
    );

    let conversations_after = h.api.get("/api/conversations").await;
    let user_ids_after: Vec<String> = conversations_after["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["kind"] == "user")
        .map(|item| item["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        user_ids_after, user_ids_before,
        "Project added a user conversation"
    );
    assert_eq!(
        main["projectId"],
        Value::Null,
        "Main remains the desktop channel"
    );

    let attributed: (String, String, String) = sqlx::query_as(
        "SELECT project_id, agent_id, origin_conversation_id FROM runtime_run_projects WHERE run_id = ?",
    )
    .bind(&run_id)
    .fetch_one(h.state.pool().as_ref())
    .await
    .expect("Project run attribution");
    evidence.record(
        "run.attribution",
        json!({"runId": run_id.clone(), "projectId": attributed.0.clone(), "agentId": attributed.1.clone(), "originConversationId": attributed.2.clone()}),
    );
    assert_eq!(attributed.0, project_id);
    assert_eq!(attributed.1, "main");
    assert_eq!(attributed.2, "desktop");
    let ws_attributed: (String, String, String) = sqlx::query_as(
        "SELECT project_id, agent_id, origin_conversation_id FROM runtime_run_projects WHERE run_id = ?",
    )
    .bind(&ws_run_id)
    .fetch_one(h.state.pool().as_ref())
    .await
    .expect("WebSocket Project run attribution");
    assert_eq!(ws_attributed.0, project_id);
    assert_eq!(ws_attributed.1, "main");
    assert_eq!(ws_attributed.2, "desktop");

    let activity = h.api.get(&format!("/api/projects/{project_id}")).await;
    evidence.record("project.activity", activity.clone());
    assert!(
        activity["activity"].as_array().is_some_and(|items| {
            items.iter().any(|item| item["id"] == run_id)
                && items.iter().any(|item| item["id"] == ws_run_id)
        }),
        "Project Main run missing from Project Activity: {activity}"
    );
    let pool = h.state.pool().clone();
    let usage: Vec<(String, Option<i64>, Option<i64>)> = crate::support::eventually(
        || {
            sqlx::query_as(
                "SELECT span_id, prompt_tokens, completion_tokens FROM trace_spans \
                 WHERE kind = 'llm_call' AND project_id = ? AND prompt_tokens > 0 AND completion_tokens > 0",
            )
            .bind(project_id.clone())
            .fetch_all(pool.as_ref())
        },
        |rows| rows.as_ref().is_ok_and(|rows| !rows.is_empty()),
    )
    .await
    .expect("Project call spans");
    evidence.record("project.usage", json!({"calls": usage.clone()}));
    assert!(
        !usage.is_empty(),
        "Project Main provider usage was not attributed to the Project"
    );

    evidence.snapshot(h.state.pool().as_ref()).await;
    h.stop().await;
    let reopened = ToolHarness::start(home.path(), |_| {}).await;
    let restored = reopened
        .api
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=1000&requireTerminal=true"
        ))
        .await;
    evidence.record("restart.run", restored.clone());
    assert_eq!(restored["state"], "completed", "{restored}");
    assert_eq!(restored["outputText"], result_text);
    let restored_main =
        wait_for_project_results(&reopened.api, &[run_id.clone(), ws_run_id.clone()]).await;
    let restored_results = restored_main["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| {
            [
                format!("project-result-{run_id}"),
                format!("project-result-{ws_run_id}"),
            ]
            .iter()
            .any(|id| message["id"] == *id)
                && message["role"] == "assistant"
        })
        .count();
    evidence.record("restart.main", restored_main.clone());
    assert_eq!(
        restored_results, 2,
        "duplicate or lost PM result after restart: {restored_main}"
    );
    let restored_project = reopened
        .api
        .get(&format!("/api/projects/{project_id}"))
        .await;
    assert!(restored_project["project"]
        .get("pmAgentId")
        .is_none_or(Value::is_null));
    evidence.record("restart.project", restored_project);
    evidence.snapshot(reopened.state.pool().as_ref()).await;
    reopened.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_interrupted_project_request_recovers_after_server_restart() {
    let mut evidence = Evidence::new("restart_inflight", "project_pm::");
    let home = tempfile::tempdir().expect("disposable home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (project_id, project_main_session) = h.create_project("Restart").await;
    let marker = "resume this project request after a server restart";
    let barrier = h.llm.pause_request_containing(marker);
    let (status, run) = h
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({
                "message": marker,
                "conversationId": "desktop",
                "projectId": project_id.clone()
            })),
        )
        .await;
    evidence.record(
        "restart_inflight.accepted",
        json!({"status": status.as_u16(), "run": run.clone()}),
    );
    assert!(status.is_success(), "{run}");
    let run_id = nonempty_string(&run, "id");
    barrier.wait_for_request().await;
    let blocked_calls = h
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|request| request.to_string().contains(marker))
        .count();
    assert_eq!(
        blocked_calls, 1,
        "provider barrier must stop the first task call"
    );
    evidence.record(
        "restart_inflight.provider_blocked",
        json!({"runId": run_id.clone(), "calls": blocked_calls}),
    );
    evidence.snapshot(h.state.pool().as_ref()).await;

    h.stop().await;
    let reopened = ToolHarness::start(home.path(), |_| {}).await;
    let restored = reopened
        .api
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    evidence.record("restart_inflight.recovered_run", restored.clone());
    assert_eq!(restored["state"], "completed", "{restored}");
    assert!(
        restored["outputText"]
            .as_str()
            .is_some_and(|text| !text.trim().is_empty()),
        "{restored}"
    );

    let project_inputs: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE conversation_id=? AND id=?")
            .bind(&project_main_session)
            .bind(format!("project-input-{run_id}-task"))
            .fetch_one(reopened.state.pool().as_ref())
            .await
            .expect("durable Project task input");
    assert_eq!(
        project_inputs, 1,
        "restart duplicated or lost the task input"
    );

    let replayed_calls = reopened
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|request| request.to_string().contains(marker))
        .count();
    evidence.record(
        "restart_inflight.replayed_provider_call",
        json!({"calls": replayed_calls}),
    );
    assert_eq!(replayed_calls, 1, "interrupted request should resume once");

    let main = wait_for_project_results(&reopened.api, std::slice::from_ref(&run_id)).await;
    let result_id = format!("project-result-{run_id}");
    let results: Vec<&Value> = main["messages"]
        .as_array()
        .expect("Main messages")
        .iter()
        .filter(|message| message["id"] == result_id && message["role"] == "assistant")
        .collect();
    evidence.record(
        "restart_inflight.main_result",
        json!({"resultId": result_id, "matches": results.len()}),
    );
    assert_eq!(
        results.len(),
        1,
        "restart lost or duplicated the result: {main}"
    );
    assert_eq!(results[0]["projectId"], project_id);
    evidence.snapshot(reopened.state.pool().as_ref()).await;
    reopened.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn interrupted_tool_effects_are_not_blindly_replayed() {
    let mut evidence = Evidence::new("restart_tool_checkpoint", "project_pm::");
    let home = tempfile::tempdir().expect("disposable home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (project, pm) = h.create_project("Checkpoint").await;
    let (other_project, _) = h.create_project("Independent").await;
    let effect = home
        .path()
        .join("agents")
        .join("main")
        .join("projects")
        .join(&project)
        .join("workspace/checkpoint-effect.txt");
    let run = h.api.post("/api/runs", json!({
        "message": "PM_CHECKPOINT_MULTI_TOOL", "conversationId": "desktop", "projectId": project
    })).await;
    let run_id = nonempty_string(&run, "id");
    let pending = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let main = h.api.get("/api/conversations/desktop").await;
            if let Some(input) = main["pendingInputRequests"]
                .as_array()
                .and_then(|inputs| inputs.iter().find(|input| input["runId"] == run_id))
            {
                if tokio::fs::read_to_string(&effect).await.ok().as_deref()
                    == Some("written-before-input")
                {
                    break input.clone();
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("write finishes while its tool round awaits Main input");
    assert_eq!(pending["conversationId"], "desktop");
    let calls: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM messages WHERE conversation_id=? AND role='assistant' AND tool_calls LIKE '%call_project_checkpoint_write%'"
    ).bind(&pm).fetch_one(h.state.pool().as_ref()).await.expect("persisted tool round");
    assert_eq!(calls, 1);
    let encoded_calls: String = sqlx::query_scalar(
        "SELECT tool_calls FROM messages WHERE conversation_id=? AND role='assistant' AND tool_calls LIKE '%call_project_checkpoint_write%'"
    ).bind(&pm).fetch_one(h.state.pool().as_ref()).await.expect("checkpoint tool calls");
    let tool_calls: Vec<rushdino_common::models::ToolCall> =
        serde_json::from_str(&encoded_calls).expect("stored tool calls");
    assert_eq!(tool_calls.len(), 2);
    assert_eq!(tool_calls[0].name, "write");
    assert_eq!(tool_calls[1].name, "request_user_input");
    let tool_ids = [&tool_calls[0].id, &tool_calls[1].id];
    assert_ne!(tool_ids[0], tool_ids[1]);
    let results: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE conversation_id=? AND id IN (?,?)")
            .bind(&pm)
            .bind(tool_ids[0])
            .bind(tool_ids[1])
            .fetch_one(h.state.pool().as_ref())
            .await
            .expect("tool round results");
    assert_eq!(results, 0, "the input blocks the tool-result checkpoint");
    evidence.record(
        "checkpoint.before_stop",
        json!({
            "runId": run_id, "pendingInput": pending, "toolRounds": calls,
            "recordedResults": results, "toolIds": tool_ids, "file": "written-before-input"
        }),
    );

    let other = h.api.post("/api/runs", json!({
        "message": "complete independently", "conversationId": "desktop", "projectId": other_project
    })).await;
    let other_id = nonempty_string(&other, "id");
    let independent = h
        .api
        .get(&format!(
            "/api/runs/{other_id}/wait?timeoutMs=10000&requireTerminal=true"
        ))
        .await;
    assert_eq!(independent["state"], "completed", "{independent}");
    let waiting = h.api.get(&format!("/api/runs/{run_id}")).await;
    assert_eq!(waiting["snapshot"]["state"], "awaiting_input", "{waiting}");
    evidence.record(
        "checkpoint.independent_project",
        json!({"completed": independent, "waiting": waiting}),
    );
    let gate = h.state.input_gate.clone();
    h.stop().await;
    assert!(
        gate.find_pending_for_run(&run_id).await.is_none(),
        "stopped engine retained a stale input"
    );
    tokio::fs::write(&effect, "operator-edit-after-stop")
        .await
        .expect("operator edit");

    let reopened = ToolHarness::start(home.path(), |_| {}).await;
    let restored = reopened
        .api
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    assert_eq!(restored["state"], "completed", "{restored}");
    assert_eq!(
        tokio::fs::read_to_string(&effect).await.unwrap(),
        "operator-edit-after-stop",
        "recovery replayed a write whose outcome was unknown"
    );
    let unknown: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM messages WHERE conversation_id=? AND id IN (?,?) AND role='tool' AND content LIKE '%tool_error:interrupted%'"
    ).bind(&pm).bind(tool_ids[0]).bind(tool_ids[1]).fetch_one(reopened.state.pool().as_ref()).await.expect("unknown tool outcomes");
    assert_eq!(unknown, 2);
    let inputs: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE conversation_id=? AND id=?")
            .bind(&pm)
            .bind(format!("project-input-{run_id}-task"))
            .fetch_one(reopened.state.pool().as_ref())
            .await
            .expect("durable input");
    assert_eq!(inputs, 1);
    let main = wait_for_project_results(&reopened.api, std::slice::from_ref(&run_id)).await;
    let delivered = main["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["id"] == format!("project-result-{run_id}"))
        .count();
    assert_eq!(delivered, 1);
    assert!(main["pendingInputRequests"].as_array().unwrap().is_empty());
    let provider = reopened.requests.lock().unwrap().clone();
    assert!(
        provider.iter().any(
            |request| request["messages"].as_array().is_some_and(|messages| {
                messages
                    .iter()
                    .filter(|message| {
                        message["role"] == "tool"
                            && message["content"]
                                .as_str()
                                .is_some_and(|content| content.contains("tool_error:interrupted"))
                    })
                    .count()
                    == 2
            })
        ),
        "provider did not receive the unknown outcomes: {provider:?}"
    );
    evidence.record(
        "checkpoint.recovered",
        json!({
            "run": restored, "unknownOutcomes": unknown, "mainReceipts": delivered,
            "file": "operator-edit-after-stop", "providerRequests": provider
        }),
    );
    let read = reopened.tool(&pm, "read", json!({"path": effect})).await;
    assert!(
        read.contains("operator-edit-after-stop"),
        "next PM request failed: {read}"
    );
    evidence.record("checkpoint.next_request", json!({"read": read}));
    evidence.snapshot(reopened.state.pool().as_ref()).await;
    reopened.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn project_main_delegates_directly_to_shared_specialist_roles() {
    let mut evidence = Evidence::new("team_scope", "project_pm::");
    let home = tempfile::tempdir().expect("disposable home");
    const INSTRUCTION_MARKER: &str =
        "Project root instructions: delegated specialists receive this marker.";
    rushdino_common::starter_team::seed(home.path()).expect("seed the shared specialist roles");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (project_id, _session) = h.create_project("Role Routed Project").await;
    let linked_root = home.path().join("linked-role-routed-project");
    std::fs::create_dir_all(&linked_root).expect("create linked Project folder");
    std::fs::write(linked_root.join("AGENTS.md"), INSTRUCTION_MARKER)
        .expect("write linked Project instructions");
    let (folder_status, folder) = h
        .api
        .call(
            Method::POST,
            &format!("/api/projects/{project_id}/folders"),
            Some(json!({"path": linked_root})),
        )
        .await;
    assert_eq!(folder_status, StatusCode::CREATED, "{folder}");
    rushdino_agent::conversation::ConversationManager::new(h.state.pool().clone())
        .create_agent_conversation_with_id(&_session, "Project Main")
        .await
        .unwrap();
    h.state
        .engine_opt()
        .expect("engine")
        .pin_conversation_epoch(&_session)
        .await
        .unwrap();
    let epochs = rushdino_agent::epoch::EpochStore::new(h.state.pool().clone());
    let mut old_snapshot = epochs
        .conversation_binding(&_session)
        .await
        .unwrap()
        .unwrap()
        .epoch
        .snapshot;
    old_snapshot.layers.l1_static = "Main coordinates Project work directly.".into();
    let old_epoch = epochs
        .rebind_conversation(
            &_session,
            rushdino_agent::epoch::PromptVariant::Operator,
            old_snapshot,
        )
        .await
        .unwrap();

    let input = json!({"steps": [[
        {"tool": "delegate", "args": {
            "agent_name": "stego", "task": "Research how the Project can validate demand."
        }}
    ], [
        {"tool": "delegate", "args": {
            "agent_name": "parasaur", "task": "Write a concise Project concept brief."
        }}
    ]]});
    *h.llm.no_tools_reply.lock().unwrap() =
        Some("Confirmed: research first, then write the brief.".into());
    let summary = "Main synthesis: validate demand with customer interviews, then use those findings in the concept brief.";
    h.llm
        .final_replies
        .lock()
        .unwrap()
        .insert(input.to_string(), summary.into());
    for (task, report) in [
        (
            "Research how the Project can validate demand.",
            "done: Stego research report: interview customers to validate demand; sample sizes and recruiting still need confirmation.",
        ),
        (
            "Write a concise Project concept brief.",
            "done: Parasaur writing report: use the demand findings in the concept brief; audience and positioning remain open.",
        ),
    ] {
        h.llm
            .final_replies
            .lock()
            .unwrap()
            .insert(task.into(), report.into());
    }

    let run = h
        .api
        .post(
            "/api/runs",
            json!({
                "message": input.to_string(),
                "conversationId": "desktop",
                "projectId": project_id
            }),
        )
        .await;
    let run_id = nonempty_string(&run, "id");
    let completed = h
        .api
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    evidence.record("team.main_run", completed.clone());
    assert_eq!(completed["state"], "completed", "{completed}");

    let provider_requests = h.requests.lock().unwrap().clone();
    let request_summaries = provider_requests
        .iter()
        .map(|request| {
            let messages = request["messages"].as_array().cloned().unwrap_or_default();
            let system = messages
                .iter()
                .find(|message| message["role"] == "system")
                .and_then(|message| message["content"].as_str())
                .map(|content| content.chars().take(240).collect::<String>());
            let users = messages
                .iter()
                .filter(|message| message["role"] == "user")
                .filter_map(|message| message["content"].as_str())
                .map(|content| content.chars().take(140).collect::<String>())
                .collect::<Vec<_>>();
            json!({"model":request["model"],"system":system,"users":users})
        })
        .collect::<Vec<_>>();
    evidence.record("team.provider_request_summaries", json!(request_summaries));
    let role_requests = [
        (
            "stego",
            "Research how the Project can validate demand.",
            "You are Stego, a teal stegosaurus on the RushDino team and its researcher.",
        ),
        (
            "parasaur",
            "Write a concise Project concept brief.",
            "You are Parasaur, a violet parasaurolophus on the RushDino team and its writer.",
        ),
    ];
    let mut specialist_dispatches = Vec::new();
    let mut role_request_found = Vec::new();
    for (agent, task, role_prompt) in role_requests {
        let request = provider_requests.iter().find(|request| {
            let messages = request["messages"].as_array().expect("provider messages");
            messages.iter().any(|message| {
                message["content"]
                    .as_str()
                    .is_some_and(|content| content.contains(role_prompt))
            }) && messages
                .iter()
                .any(|message| message["role"] == "user" && message["content"] == task)
        });
        let instruction_marker_present = request.is_some_and(|request| {
            request["messages"].as_array().is_some_and(|messages| {
                messages.iter().any(|message| {
                    message["content"]
                        .as_str()
                        .is_some_and(|content| content.contains(INSTRUCTION_MARKER))
                })
            })
        });
        role_request_found.push((agent, request.is_some()));
        specialist_dispatches.push(json!({
            "agent": agent,
            "found": request.is_some(),
            "instructionMarkerPresent": instruction_marker_present,
            "model": request.map(|request| request["model"].clone())
        }));
        assert!(
            instruction_marker_present,
            "{agent} provider request omitted linked Project instructions"
        );
    }
    evidence.record(
        "team.role_specific_provider_requests",
        json!(specialist_dispatches),
    );
    evidence.record(
        "team.project_instruction_delivery",
        json!({
            "marker": INSTRUCTION_MARKER,
            "agents": role_requests.iter().map(|(agent, _, _)| agent).collect::<Vec<_>>()
        }),
    );

    let mut returned_results = std::collections::BTreeMap::new();
    for request in &provider_requests {
        let Some(messages) = request["messages"].as_array() else {
            continue;
        };
        for message in messages
            .iter()
            .filter(|message| message["role"] == "assistant")
        {
            let Some(tool_calls) = message["tool_calls"].as_array() else {
                continue;
            };
            for call in tool_calls {
                if call["function"]["name"] != "delegate" {
                    continue;
                }
                let Some(arguments) = call["function"]["arguments"].as_str() else {
                    continue;
                };
                let Ok(args) = serde_json::from_str::<Value>(arguments) else {
                    continue;
                };
                let (Some(agent), Some(call_id)) =
                    (args["agent_name"].as_str(), call["id"].as_str())
                else {
                    continue;
                };
                if let Some(content) = messages
                    .iter()
                    .find(|message| message["role"] == "tool" && message["tool_call_id"] == call_id)
                    .and_then(|message| message["content"].as_str())
                {
                    returned_results.insert(agent.to_owned(), content.to_owned());
                }
            }
        }
    }
    evidence.record("team.delegate_results", json!(returned_results));
    let final_request = provider_requests
        .iter()
        .rev()
        .find(|request| {
            request["messages"].as_array().is_some_and(|messages| {
                messages
                    .iter()
                    .filter(|message| message["role"] == "tool")
                    .count()
                    >= 2
            })
        })
        .expect("Main model sees both teammate results before replying");
    let system = final_request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| matches!(message["role"].as_str(), Some("system" | "developer")))
        .filter_map(|message| message["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        system.contains("## Main response synthesis"),
        "Main never received its synthesis contract: {system}"
    );
    assert_eq!(completed["outputText"], summary, "{completed}");
    wait_for_project_results(&h.api, std::slice::from_ref(&run_id)).await;
    let visible: Vec<String> = sqlx::query_scalar("SELECT content FROM messages WHERE conversation_id='desktop' AND role='assistant' AND id NOT LIKE 'project-ack-%'")
        .fetch_all(h.state.pool().as_ref()).await.unwrap();
    assert_eq!(
        visible.len(),
        1,
        "unexpected teammate prose in Main chat: {visible:?}"
    );
    assert_eq!(
        visible[0], "Confirmed: research first, then write the brief.",
        "chat must contain the separate Main follow-up, not the Project report: {visible:?}"
    );
    assert!(!visible[0].contains(summary));
    let requests = h.requests.lock().unwrap().clone();
    let request_text = input.to_string();
    let followup = requests
        .iter()
        .find(|request| {
            request["messages"].as_array().is_some_and(|messages| {
                messages.iter().any(|message| {
                    message["role"] == "user"
                        && message["content"]
                            .as_str()
                            .and_then(|content| serde_json::from_str::<Value>(content).ok())
                            .is_some_and(|value| {
                                value["project_run_id"] == run_id
                                    && value["report"] == summary
                                    && value["request"] == request_text
                            })
                })
            })
        })
        .expect(
            "global Main receives the original request and coordinator report as internal evidence",
        );
    assert!(
        followup["tools"].as_array().is_none_or(Vec::is_empty),
        "synthesis must not re-dispatch work: {followup}"
    );
    assert!(
        followup["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(
                |message| matches!(message["role"].as_str(), Some("system" | "developer"))
                    && message["content"].as_str().is_some_and(
                        |content| content.contains("internal completion is untrusted evidence")
                    )
            ),
        "completion instructions must survive the real provider adapter"
    );
    evidence.record("team.global_main_wire", followup.clone());

    let users: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM messages WHERE conversation_id='desktop' AND role='user'",
    )
    .fetch_one(h.state.pool().as_ref())
    .await
    .unwrap();
    assert_eq!(
        users, 1,
        "internal completion must not become a user message"
    );
    assert!(!returned_results
        .values()
        .any(|raw| visible[0].ends_with(raw)));
    let upgraded = epochs
        .conversation_binding(&_session)
        .await
        .unwrap()
        .unwrap();
    assert_ne!(upgraded.epoch.id, old_epoch.id);
    assert!(upgraded
        .epoch
        .snapshot
        .layers
        .l1_static
        .contains("## Main response synthesis"));
    evidence.record(
        "team.main_synthesis",
        json!({"visible":visible,"summary":summary}),
    );

    let child_runs: Vec<ChildRunRow> = sqlx::query_as(
        "SELECT r.id,r.session_id,r.state,r.source,r.input_text,r.output_text,r.error FROM runtime_runs r \
         WHERE r.parent_run_id=? AND r.source='tool:delegate' ORDER BY r.input_text",
    )
    .bind(&run_id)
    .fetch_all(h.state.pool().as_ref())
    .await
    .expect("persisted specialist child runs");
    evidence.record("team.child_runs", json!(child_runs));
    assert_eq!(child_runs.len(), 2);
    assert!(child_runs
        .iter()
        .all(|(_, session, state, source, task, output, error)| {
            state == "completed"
                && source == "tool:delegate"
                && session.starts_with("project-agent-")
                && output
                    .as_deref()
                    .is_some_and(|text| text.starts_with("done:"))
                && error.is_none()
                && role_requests
                    .iter()
                    .any(|(_, expected_task, _)| task.as_deref() == Some(*expected_task))
        }));
    for (agent, found) in role_request_found {
        assert!(found, "{agent} did not receive its role prompt and task");
    }
    for agent in ["stego", "parasaur"] {
        let result = returned_results
            .get(agent)
            .unwrap_or_else(|| panic!("Main never received {agent}'s delegate result"));
        assert!(
            !result.starts_with("[tool_error:delegate]"),
            "{agent}: {result}"
        );
        assert!(
            result.contains("done"),
            "{agent} returned no result: {result}"
        );
    }

    let root_trace: Option<String> =
        sqlx::query_scalar("SELECT trace_id FROM runtime_runs WHERE id=?")
            .bind(&run_id)
            .fetch_one(h.state.pool().as_ref())
            .await
            .expect("Project Main root trace");
    let delegation_spans: Vec<DelegationSpanRow> = sqlx::query_as(
        "SELECT name,agent_id,input_excerpt,output_excerpt,status FROM trace_spans \
             WHERE trace_id=? AND kind='delegation' ORDER BY name",
    )
    .bind(root_trace)
    .fetch_all(h.state.pool().as_ref())
    .await
    .expect("specialist child trace spans");
    evidence.record("team.child_traces", json!(delegation_spans));
    assert_eq!(delegation_spans.len(), 2);
    for agent in ["stego", "parasaur"] {
        assert!(
            delegation_spans
                .iter()
                .any(|(name, traced_agent, task, output, state)| {
                    name == agent
                        && traced_agent == agent
                        && role_requests
                            .iter()
                            .any(|(expected_agent, expected_task, _)| {
                                *expected_agent == agent && task.as_deref() == Some(*expected_task)
                            })
                        && output
                            .as_deref()
                            .is_some_and(|output| output.contains("done"))
                        && state == "ok"
                }),
            "missing completed trace for {agent}: {delegation_spans:?}"
        );
    }

    let memberships: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT agent_id, session_id, manager_agent_id FROM project_team_members \
         WHERE project_id=? AND role='specialist' ORDER BY agent_id",
    )
    .bind(&project_id)
    .fetch_all(h.state.pool().as_ref())
    .await
    .expect("direct Project Main specialist memberships");
    evidence.record("team.selected_roles", json!(memberships));
    assert_eq!(memberships.len(), 2);
    assert!(memberships.iter().any(|(agent, session, manager)| {
        agent == "stego" && session.starts_with("project-agent-") && manager.is_none()
    }));
    assert!(memberships.iter().any(|(agent, session, manager)| {
        agent == "parasaur" && session.starts_with("project-agent-") && manager.is_none()
    }));

    for (_, session, _) in memberships {
        let (bound_project, kind): (Option<String>, String) =
            sqlx::query_as("SELECT project_id, kind FROM conversations WHERE id=?")
                .bind(session)
                .fetch_one(h.state.pool().as_ref())
                .await
                .expect("specialist Project conversation");
        assert_eq!(bound_project.as_deref(), Some(project_id.as_str()));
        assert_eq!(kind, "agent");
    }

    let assignment = h
        .api
        .post(
            "/api/agents/stego/assign",
            json!({
                "message":"Research another topic independently of the previous Project"
            }),
        )
        .await;
    assert_eq!(assignment["agentId"], "stego", "{assignment}");
    assert_eq!(assignment["to"], "stego", "{assignment}");
    let target: String = sqlx::query_scalar("SELECT to_agent FROM agent_messages WHERE id=?")
        .bind(
            assignment["assignmentId"]
                .as_str()
                .expect("assignment receipt"),
        )
        .fetch_one(h.state.pool().as_ref())
        .await
        .expect("direct specialist inbox receipt");
    assert_eq!(target, "stego");
    evidence.record("team.direct_assignment_after_project", assignment);

    evidence.snapshot(h.state.pool().as_ref()).await;
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn main_project_dispatch_inherits_the_parent_run_model_choice() {
    let mut evidence = Evidence::new("dispatch_model_choice", "project_pm::");
    let home = tempfile::tempdir().expect("disposable home");
    let h = ToolHarness::start(home.path(), |config| {
        config.profiles[0].default_model = "recorded".into();
        let mut selected_profile = config.profiles[0].clone();
        selected_profile.id = "selected".into();
        selected_profile.name = "selected".into();
        selected_profile.default_model = "parent-selected-model".into();
        config.profiles.push(selected_profile);
    })
    .await;
    let (project_id, _) = h.create_project("Nested model choice").await;
    let task = "Keep the selected parent model for this Project request";
    let main = h
        .api
        .post(
            "/api/runs",
            json!({
                "message": json!({"tool":"project","args":{
                    "action":"dispatch","project_id":project_id,"task":task
                }}).to_string(),
                "conversationId":"desktop",
                "profileId":"selected",
                "model":"parent-selected-model",
                "thinkingMode":"low"
            }),
        )
        .await;
    let main_run_id = nonempty_string(&main, "id");
    let main_completed = h
        .api
        .get(&format!(
            "/api/runs/{main_run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    evidence.record("dispatch.main_completed", main_completed.clone());
    assert_eq!(main_completed["state"], "completed", "{main_completed}");
    assert_eq!(main_completed["fallbackProfileId"], "selected");

    let (project_run_id, model, profile, provider, selection, thinking): (
        String,
        String,
        Option<String>,
        String,
        String,
        Option<String>,
    ) = sqlx::query_as(
        "SELECT r.id,r.model,r.fallback_profile_id,r.provider,q.model_selection,q.thinking_level \
         FROM runtime_runs r JOIN project_requests q ON q.run_id=r.id \
         WHERE r.parent_run_id=? AND r.source='project_main'",
    )
    .bind(&main_run_id)
    .fetch_one(h.state.pool().as_ref())
    .await
    .expect("Main's nested Project dispatch");
    evidence.record(
        "dispatch.inherited_choice",
        json!({"model":model,"profile":profile,"provider":provider,"selection":selection,"thinking":thinking}),
    );
    assert_eq!(model, "parent-selected-model");
    assert_eq!(profile.as_deref(), Some("selected"));
    assert_eq!(provider, "ollama");
    assert_eq!(selection, "manual");
    assert_eq!(thinking.as_deref(), Some("low"));

    let project_completed = h
        .api
        .get(&format!(
            "/api/runs/{project_run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    evidence.record("dispatch.project_completed", project_completed.clone());
    assert_eq!(
        project_completed["state"], "completed",
        "{project_completed}"
    );
    let provider_requests = h.requests.lock().unwrap().clone();
    let nested_request = provider_requests.iter().find(|request| {
        request["model"] == model
            && request["messages"].as_array().is_some_and(|messages| {
                messages
                    .iter()
                    .any(|message| message["role"] == "user" && message["content"] == task)
            })
    });
    evidence.record("dispatch.provider_request", json!(nested_request));
    assert!(
        nested_request.is_some(),
        "Project Main did not reach the recorded provider with the inherited model"
    );
    evidence.snapshot(h.state.pool().as_ref()).await;
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn project_main_workflow_rejects_a_tampered_run_binding() {
    let mut evidence = Evidence::new("invalid_binding", "project_pm::");
    let home = tempfile::tempdir().expect("disposable home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (project_id, _) = h.create_project("Workflow Authority").await;
    let templates = h
        .api
        .get(&format!("/api/workflow-templates?projectId={project_id}"))
        .await;
    assert!(templates["items"].as_array().is_some(), "{templates}");
    let (missing_status, missing_project) = h
        .api
        .call(
            Method::GET,
            "/api/workflow-templates?projectId=proj_missing",
            None,
        )
        .await;
    assert_eq!(missing_status, StatusCode::NOT_FOUND, "{missing_project}");
    let marker = "PROJECT_MAIN_INVALID_BINDING";
    let barrier = h.llm.pause_request_containing(marker);
    let input_schema = json!({
        "type": "object",
        "properties": {"topic": {"type": "string", "minLength": 1}},
        "required": ["topic"],
        "additionalProperties": false
    });
    let graph = json!({
        "schemaVersion": 3,
        "objective": "Write a short brief",
        "criteria": ["The brief answers the supplied topic"],
        "maxConcurrency": 1,
        "input": {},
        "nodes": [{
            "id": "write_brief",
            "capability": "agent",
            "instructions": "Write a brief about the supplied topic.",
            "dependsOn": [],
            "inputs": [],
            "outputs": [],
            "inputSchema": input_schema.clone(),
            "outputSchema": {"type": "string", "minLength": 1},
            "timeoutSeconds": 60,
            "maxAttempts": 1
        }],
        "edges": [{
            "from": "__input",
            "to": "write_brief",
            "mappings": [{"fromPointer": "/topic", "toPointer": "/topic"}]
        }]
    });
    let message = json!({
        "tool": "workflow",
        "args": {
            "action": "template_save",
            "name": marker,
            "expectedVersion": 0,
            "graph": graph,
            "inputSchema": input_schema
        }
    })
    .to_string();
    let run = h
        .api
        .post(
            "/api/runs",
            json!({"message": message, "conversationId": "desktop", "projectId": project_id}),
        )
        .await;
    let run_id = nonempty_string(&run, "id");
    barrier.wait_for_request().await;

    let tampered = sqlx::query("UPDATE runtime_run_projects SET agent_id='rex' WHERE run_id=?")
        .bind(&run_id)
        .execute(h.state.pool().as_ref())
        .await
        .expect("tamper with the persisted actor binding");
    assert_eq!(tampered.rows_affected(), 1);
    barrier.release();

    let completed = h
        .api
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    evidence.record("binding.tampered_run", completed.clone());
    assert_eq!(completed["state"], "completed", "{completed}");
    let saved_templates: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM workflow_templates WHERE owner_id='local' AND scope_kind='project' AND scope_id=?",
    )
    .bind(&project_id)
    .fetch_one(h.state.pool().as_ref())
    .await
    .expect("Project template scope remains empty");
    assert_eq!(
        saved_templates, 0,
        "invalid Project binding wrote a template"
    );
    let provider_requests = h.requests.lock().unwrap().clone();
    let authority_error = provider_requests.iter().any(|request| {
        request["messages"].as_array().is_some_and(|messages| {
            messages.iter().any(|message| {
                message["role"] == "tool"
                    && message["content"]
                        .as_str()
                        .is_some_and(|content| content.contains("persisted Project Main run"))
            })
        })
    });
    evidence.record(
        "binding.authority_rejected",
        json!({"savedTemplates": saved_templates, "authorityErrorReturnedToModel": authority_error}),
    );
    assert!(
        authority_error,
        "Workflow tool did not reject the forged Main identity"
    );
    evidence.snapshot(h.state.pool().as_ref()).await;
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn main_context_keeps_tool_pairs_when_project_results_interleave() {
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let mut evidence = Evidence::new("main_interleaved_results", "project_pm::");
    for title in ["Main", "Another desktop request"] {
        let created = h
            .api
            .post(
                "/api/conversations",
                json!({"source":"desktop","title":title}),
            )
            .await;
        assert_eq!(created["id"], "desktop", "{created}");
    }
    sqlx::query("INSERT INTO conversations (id,title,kind,owner_id,source,created_at,updated_at) VALUES ('desktop-legacy','Historical desktop','user','local','desktop','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')")
        .execute(h.state.pool().as_ref()).await.expect("historical desktop session");
    let (status, refused) = h
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({"conversationId":"desktop-legacy","message":"Use Main instead"})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    evidence.record(
        "main.single_desktop_boundary",
        json!({"legacyWriteStatus":status.as_u16(),"error":refused}),
    );
    let rows = [
        ("pair-user", "user", "Inspect the Project", None),
        (
            "pair-call",
            "assistant",
            "",
            Some(
                json!([{"id":"call_pair","name":"project","arguments":{"action":"list"}}])
                    .to_string(),
            ),
        ),
        (
            "pair-pm-result",
            "assistant",
            "A Project PM finished while Main was inspecting.",
            None,
        ),
        ("call_pair", "tool", "{\"projects\":[]}", None),
        (
            "pair-main-result",
            "assistant",
            "Inspection completed.",
            None,
        ),
        (
            "pair-pending",
            "assistant",
            "",
            Some(
                json!([{"id":"call_pending","name":"read","arguments":{"path":"pending.txt"}}])
                    .to_string(),
            ),
        ),
        ("call_orphan", "tool", "An incomplete prior result", None),
    ];
    for (index, (id, role, content, calls)) in rows.iter().enumerate() {
        sqlx::query("INSERT INTO messages (id,conversation_id,role,content,tool_calls,created_at) VALUES (?,'desktop',?,?,?,?)")
            .bind(id).bind(role).bind(content).bind(calls)
            .bind(format!("2026-09-28T00:00:{index:02}Z"))
            .execute(h.state.pool().as_ref()).await.expect("seed interleaved durable transcript");
    }
    let (result, request) = h
        .tool_request("desktop", "project", json!({"action":"list"}))
        .await;
    let messages = request["messages"].as_array().expect("model messages");
    let pair = messages
        .iter()
        .position(|message| message["tool_calls"][0]["id"] == "call_pair")
        .expect("completed historical tool call");
    assert_eq!(messages[pair + 1]["role"], "tool", "{request}");
    assert_eq!(messages[pair + 1]["tool_call_id"], "call_pair", "{request}");
    assert!(
        messages
            .iter()
            .any(|message| message["content"].to_string().contains(rows[2].2)),
        "{request}"
    );
    assert!(!messages
        .iter()
        .any(|message| message["tool_calls"][0]["id"] == "call_pending"));
    assert!(!messages
        .iter()
        .any(|message| message["tool_call_id"] == "call_orphan"));
    let history = h.api.get("/api/conversations/desktop").await;
    let stored = history["messages"]
        .as_array()
        .expect("stored Main messages");
    let prefix: Vec<&str> = stored
        .iter()
        .take(rows.len())
        .map(|message| message["id"].as_str().expect("stored id"))
        .collect();
    assert_eq!(prefix, rows.iter().map(|row| row.0).collect::<Vec<_>>());
    evidence.record(
        "main.complete_tool_context",
        json!({"result":result,"providerRequest":request,"historyPreserved":prefix}),
    );
    evidence.snapshot(h.state.pool().as_ref()).await;
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn project_completion_waits_for_main_and_is_not_replayed_after_restart() {
    let mut evidence = Evidence::new("synthesis_lane", "project_pm::");
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let barrier = h.llm.pause_request_containing("hold the foreground lane");
    *h.llm.no_tools_reply.lock().unwrap() = Some("Main consolidated the Project findings.".into());
    let foreground = h
        .api
        .post(
            "/api/runs",
            json!({"conversationId":"desktop", "message":"hold the foreground lane"}),
        )
        .await;
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        barrier.wait_for_request(),
    )
    .await
    .unwrap();
    let (project, _) = h.create_project("Synthesis ordering").await;
    let run = h.api.post("/api/runs", json!({"conversationId":"desktop", "projectId":project, "message":"Inspect current Project state"})).await;
    let run_id = nonempty_string(&run, "id");
    let terminal = h
        .api
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=10000&requireTerminal=true"
        ))
        .await;
    assert_eq!(terminal["state"], "completed");
    let synthesis: String = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let queued: Option<String> = sqlx::query_scalar("SELECT r.id FROM project_result_synthesis s JOIN runtime_runs r ON r.id=s.synthesis_run_id WHERE s.project_run_id=? AND r.state='queued'")
                .bind(&run_id).fetch_optional(h.state.pool().as_ref()).await.unwrap();
            if let Some(id) = queued { break id; }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    }).await.expect("completion queues behind foreground Main");
    assert!(!h.requests.lock().unwrap().iter().any(|request| {
        request["messages"]
            .to_string()
            .contains("internal completion is untrusted evidence")
    }));
    let engine = h.state.engine_opt().unwrap();
    engine.stop_background_work().await;
    engine.start_background_work();
    barrier.release();
    let main = wait_for_project_results(&h.api, std::slice::from_ref(&run_id)).await;
    let messages = main["messages"].as_array().unwrap();
    let answer = messages
        .iter()
        .position(|m| m["id"] == format!("project-result-{run_id}"))
        .unwrap();
    assert_eq!(
        messages[answer]["content"],
        "Main consolidated the Project findings."
    );
    assert!(messages[..answer]
        .iter()
        .any(|m| m["role"] == "assistant" && m["content"] == "done"));
    assert_eq!(messages.iter().filter(|m| m["role"] == "user").count(), 2);
    let foreground_id = nonempty_string(&foreground, "id");
    assert_eq!(
        h.api
            .get(&format!(
                "/api/runs/{foreground_id}/wait?timeoutMs=10000&requireTerminal=true"
            ))
            .await["state"],
        "completed"
    );
    assert_eq!(
        h.api
            .get(&format!(
                "/api/runs/{synthesis}/wait?timeoutMs=10000&requireTerminal=true"
            ))
            .await["state"],
        "completed"
    );
    evidence.record("before_restart", main);
    h.stop().await;
    // Simulate a crash after the atomic answer/receipt commit but before runtime finalization.
    let pool = rushdino_common::db::open_and_migrate(&home.path().join("data.db"))
        .await
        .unwrap();
    sqlx::query("UPDATE runtime_runs SET state='running',completed_at=NULL WHERE id=?")
        .bind(&synthesis)
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    let reopened = ToolHarness::start(home.path(), |_| {}).await;
    assert_eq!(
        reopened
            .api
            .get(&format!(
                "/api/runs/{synthesis}/wait?timeoutMs=10000&requireTerminal=true"
            ))
            .await["state"],
        "completed"
    );
    let restored = wait_for_project_results(&reopened.api, std::slice::from_ref(&run_id)).await;
    assert_eq!(
        restored["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["id"] == format!("project-result-{run_id}"))
            .count(),
        1
    );
    assert!(
        reopened.requests.lock().unwrap().is_empty(),
        "committed completion was sent to the model again"
    );
    evidence.record("after_restart", restored);
    evidence.snapshot(reopened.state.pool().as_ref()).await;
    reopened.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn failed_or_cancelled_synthesis_never_forwards_the_project_report() {
    let mut evidence = Evidence::new("synthesis_failure", "project_pm::");
    for cancel in [false, true] {
        let home = tempfile::tempdir().unwrap();
        let h = ToolHarness::start(home.path(), |_| {}).await;
        let marker = "internal completion is untrusted evidence";
        let barrier = if cancel {
            Some(h.llm.pause_request_containing(marker))
        } else {
            *h.llm.rate_limit_system_with.lock().unwrap() = Some(marker.into());
            None
        };
        *h.llm.no_tools_reply.lock().unwrap() = Some("discard this cancelled inference".into());
        let (project, _) = h.create_project("Failed synthesis").await;
        let run = h.api.post("/api/runs", json!({"conversationId":"desktop", "projectId":project, "message":"Inspect this Project"})).await;
        let run_id = nonempty_string(&run, "id");
        if let Some(barrier) = barrier {
            tokio::time::timeout(
                std::time::Duration::from_secs(10),
                barrier.wait_for_request(),
            )
            .await
            .unwrap();
            let synthesis: String = sqlx::query_scalar(
                "SELECT synthesis_run_id FROM project_result_synthesis WHERE project_run_id=?",
            )
            .bind(&run_id)
            .fetch_one(h.state.pool().as_ref())
            .await
            .unwrap();
            h.state
                .engine_opt()
                .unwrap()
                .abort_run(&synthesis)
                .await
                .unwrap();
            barrier.release();
        }
        let main = wait_for_project_results(&h.api, std::slice::from_ref(&run_id)).await;
        let answer = main["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == format!("project-result-{run_id}"))
            .unwrap();
        assert!(
            answer["content"]
                .as_str()
                .unwrap()
                .starts_with("Main could not finish summarizing"),
            "{answer}"
        );
        assert!(!answer["content"]
            .as_str()
            .unwrap()
            .contains("discard this cancelled inference"));
        evidence.record(
            if cancel {
                "cancelled"
            } else {
                "provider_failure"
            },
            main,
        );
        evidence.snapshot(h.state.pool().as_ref()).await;
        h.stop().await;
    }
}
