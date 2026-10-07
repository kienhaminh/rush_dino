//! Project PM lifecycle contracts over signed HTTP and a recorded LLM.
//!
//! Failure modes covered here:
//! - a Project has no stable PM identity, or list/detail disagree on it;
//! - ensuring a PM twice creates another identity, including for a legacy Project;
//! - a desktop request with projectId is rejected or loses PM attribution;
//! - a Project request creates a user conversation instead of staying in Main;
//! - PM output is missing, delivered more than once, or lost on restart;
//! - Project Activity and spend omit the PM run.
//! - an interrupted tool round replays a completed write or loses its pending input;
//! - one PM awaiting input blocks another Project or its own subsequent requests.
//! - a PM result interleaves with Main's tool round and invalidates its next model request.
use crate::support::tool_llm::ToolHarness;

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

use crate::support::project_evidence::{
    assert_pm_state, nonempty_string, wait_for_project_results, Evidence,
};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn projects_reuse_rex_with_separate_pm_sessions() {
    let mut evidence = Evidence::new("global_pm_sessions", "project_pm::");
    let home = tempfile::tempdir().expect("disposable home");
    let h = ToolHarness::start(home.path(), |_| {}).await;

    let (alpha, alpha_pm) = h.create_project("Alpha Sessions").await;
    let (beta, beta_pm) = h.create_project("Beta Sessions").await;
    assert_ne!(alpha_pm, beta_pm, "each Project PM has an isolated session");

    let sessions: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT project_id, agent_id, session_id FROM project_pm WHERE project_id IN (?, ?) ORDER BY project_id",
    )
    .bind(&alpha)
    .bind(&beta)
    .fetch_all(h.state.pool().as_ref())
    .await
    .expect("Project PM assignments and sessions");
    evidence.record("pm.sessions", json!(sessions));
    assert_eq!(sessions.len(), 2);
    assert!(sessions
        .iter()
        .all(|(_, agent, session)| agent == "rex" && session != "rex"));
    assert!(sessions
        .iter()
        .any(|(project, _, session)| { project == &alpha && session == &alpha_pm }));
    assert!(sessions
        .iter()
        .any(|(project, _, session)| { project == &beta && session == &beta_pm }));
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

    let alpha_session = &sessions
        .iter()
        .find(|(project, _, _)| project == &alpha)
        .unwrap()
        .2;
    let beta_session = &sessions
        .iter()
        .find(|(project, _, _)| project == &beta)
        .unwrap()
        .2;
    let alpha_messages: Vec<String> =
        sqlx::query_scalar("SELECT content FROM messages WHERE conversation_id=? AND role='user'")
            .bind(alpha_session)
            .fetch_all(h.state.pool().as_ref())
            .await
            .expect("Alpha PM transcript");
    let beta_messages: Vec<String> =
        sqlx::query_scalar("SELECT content FROM messages WHERE conversation_id=? AND role='user'")
            .bind(beta_session)
            .fetch_all(h.state.pool().as_ref())
            .await
            .expect("Beta PM transcript");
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
    let h = ToolHarness::start(home.path(), |_| {}).await;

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
    let pm_agent_id = nonempty_string(&created, "pmAgentId");
    assert_pm_state(&created, "pmState");

    let (status, first) = h
        .api
        .call(
            Method::POST,
            &format!("/api/projects/{project_id}/pm"),
            Some(json!({})),
        )
        .await;
    evidence.record(
        "pm.ensure.first",
        json!({"status": status.as_u16(), "body": first}),
    );
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["agentId"], pm_agent_id, "{first}");
    assert_pm_state(&first, "state");

    let (status, second) = h
        .api
        .call(
            Method::POST,
            &format!("/api/projects/{project_id}/pm"),
            Some(json!({})),
        )
        .await;
    evidence.record(
        "pm.ensure.repeat",
        json!({"status": status.as_u16(), "body": second}),
    );
    assert_eq!(status, StatusCode::OK, "{second}");
    assert_eq!(
        second["agentId"], first["agentId"],
        "ensure must be idempotent"
    );
    assert_eq!(second["state"], first["state"], "{first} then {second}");

    let listed = h.api.get("/api/projects").await;
    evidence.record("projects.list", listed.clone());
    let summary = listed["items"]
        .as_array()
        .expect("project summaries")
        .iter()
        .find(|item| item["id"] == project_id)
        .expect("created Project in list");
    assert_eq!(summary["pmAgentId"], pm_agent_id, "{summary}");
    assert_pm_state(summary, "pmState");

    let detail = h.api.get(&format!("/api/projects/{project_id}")).await;
    evidence.record("project.detail", detail.clone());
    assert_eq!(detail["project"]["pmAgentId"], pm_agent_id, "{detail}");
    assert_pm_state(&detail["project"], "pmState");

    let (status, missing) = h
        .api
        .call(
            Method::POST,
            "/api/projects/proj_missing/pm",
            Some(json!({})),
        )
        .await;
    evidence.record(
        "pm.ensure.missing",
        json!({"status": status.as_u16(), "body": missing}),
    );
    assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");

    sqlx::query(
        "INSERT INTO projects (id, name, description, path, created_at, updated_at) \
         VALUES ('proj_legacy_pm', 'Legacy', '', '', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
    )
    .execute(h.state.pool().as_ref())
    .await
    .expect("insert legacy Project without PM metadata");
    let (status, legacy) = h
        .api
        .call(
            Method::POST,
            "/api/projects/proj_legacy_pm/pm",
            Some(json!({})),
        )
        .await;
    evidence.record(
        "pm.ensure.legacy",
        json!({"status": status.as_u16(), "body": legacy}),
    );
    assert_eq!(status, StatusCode::OK, "{legacy}");
    let legacy_id = nonempty_string(&legacy, "agentId");
    let (status, legacy_repeat) = h
        .api
        .call(
            Method::POST,
            "/api/projects/proj_legacy_pm/pm",
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{legacy_repeat}");
    assert_eq!(legacy_repeat["agentId"], legacy_id, "{legacy_repeat}");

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
                "projectId": project_id
            })),
        )
        .await;
    evidence.record(
        "project.request",
        json!({"status": status.as_u16(), "body": run}),
    );
    assert!(status.is_success(), "{run}");
    let run_id = run["id"].as_str().expect("PM run id").to_owned();
    let completed = h
        .api
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    evidence.record("project.request.completed", completed.clone());
    assert_eq!(completed["state"], "completed", "{completed}");
    let result_text = completed["outputText"]
        .as_str()
        .filter(|text| !text.trim().is_empty())
        .expect("PM result text")
        .to_owned();

    let ws_text = "Refresh the Alpha search screen";
    let ws_reply = h
        .api
        .turn_with("desktop", ws_text, json!({"project_id": project_id}))
        .await;
    evidence.record("project.request.websocket", ws_reply.clone());
    assert_eq!(ws_reply["type"], "assistant_message", "{ws_reply}");
    let ws_run_id = ws_reply["run_id"]
        .as_str()
        .expect("WebSocket PM run")
        .to_owned();
    let ws_completed = h
        .api
        .get(&format!(
            "/api/runs/{ws_run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    evidence.record("project.request.websocket.completed", ws_completed.clone());
    assert_eq!(ws_completed["state"], "completed", "{ws_completed}");

    let project_runs_before_invalid_origin: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM runtime_run_projects WHERE project_id=?")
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
                "conversationId": pm_agent_id,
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
        sqlx::query_scalar("SELECT COUNT(*) FROM runtime_run_projects WHERE project_id=?")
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
                    .is_some_and(|content| content.contains(&result_text))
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
                    .is_some_and(|content| content.contains("done"))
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
    assert_eq!(attributed.1, pm_agent_id);
    assert_eq!(attributed.2, "desktop");
    let ws_attributed: (String, String, String) = sqlx::query_as(
        "SELECT project_id, agent_id, origin_conversation_id FROM runtime_run_projects WHERE run_id = ?",
    )
    .bind(&ws_run_id)
    .fetch_one(h.state.pool().as_ref())
    .await
    .expect("WebSocket Project run attribution");
    assert_eq!(ws_attributed.0, project_id);
    assert_eq!(ws_attributed.1, pm_agent_id);
    assert_eq!(ws_attributed.2, "desktop");

    let activity = h.api.get(&format!("/api/projects/{project_id}")).await;
    evidence.record("project.activity", activity.clone());
    assert!(
        activity["activity"].as_array().is_some_and(|items| {
            items.iter().any(|item| item["id"] == run_id)
                && items.iter().any(|item| item["id"] == ws_run_id)
        }),
        "PM run missing from Project Activity: {activity}"
    );
    let spend: Vec<(String, Option<i64>, Option<i64>)> = sqlx::query_as(
        "SELECT reservation_id, prompt_tokens, completion_tokens FROM spend_ledger \
         WHERE project_id = ? AND prompt_tokens > 0 AND completion_tokens > 0",
    )
    .bind(&project_id)
    .fetch_all(h.state.pool().as_ref())
    .await
    .expect("Project spend ledger");
    evidence.record("project.spend", json!({"reservations": spend.clone()}));
    assert!(
        !spend.is_empty(),
        "Project PM provider usage was not attributed to spend"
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
    assert_eq!(restored_project["project"]["pmAgentId"], pm_agent_id);
    assert_eq!(restored_project["project"]["pmState"], "ready");
    evidence.record("restart.project", restored_project);
    evidence.snapshot(reopened.state.pool().as_ref()).await;
    reopened.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_interrupted_project_request_recovers_after_server_restart() {
    let mut evidence = Evidence::new("restart_inflight", "project_pm::");
    let home = tempfile::tempdir().expect("disposable home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (project_id, pm_agent_id) = h.create_project("Restart").await;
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
            .bind(&pm_agent_id)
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
        .join("rex")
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
async fn project_pm_delegates_global_agents_with_project_scoped_sessions() {
    let mut evidence = Evidence::new("team_scope", "project_pm::");
    let home = tempfile::tempdir().expect("disposable home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (alpha, alpha_session) = h.create_project("Alpha Team").await;
    let (beta, beta_session) = h.create_project("Beta Team").await;

    let forbidden_creation = h
        .tool(
            &alpha_session,
            "spawn_agents",
            json!({
                "name": "project-only-writer",
                "description": "Must not be created by a Project PM",
                "system_prompt": "Write specs.",
                "temperament": "diligent"
            }),
        )
        .await;
    evidence.record("team.pm_creation_refused", json!(forbidden_creation));
    assert!(
        forbidden_creation.contains("tool not found"),
        "{forbidden_creation}"
    );
    let project_definition_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM project_team_members WHERE project_id=? AND role='specialist'",
    )
    .bind(&alpha)
    .fetch_one(h.state.pool().as_ref())
    .await
    .expect("no definition created by PM");
    assert_eq!(project_definition_count, 0);

    let shared_definition: Value = serde_json::from_str(
        &h.tool(
            "desktop",
            "spawn_agents",
            json!({
                "name": "shared-spec-writer",
                "description": "Writes and reviews Project specifications",
                "system_prompt": "Review the assigned Project material and report concrete findings.",
                "tools": "read",
                "temperament": "diligent"
            }),
        )
        .await,
    )
    .expect("Main created a global agent");
    evidence.record("team.global_definition", shared_definition.clone());
    assert_eq!(shared_definition["status"], "created");
    let agent_id = shared_definition["agent"]["name"]
        .as_str()
        .expect("global agent ID")
        .to_owned();
    assert_eq!(agent_id, "shared-spec-writer");

    let alpha_list: Value = serde_json::from_str(
        &h.tool(&alpha_session, "agent_team", json!({"action": "list"}))
            .await,
    )
    .expect("Alpha can list global definitions");
    evidence.record("team.alpha_list", alpha_list.clone());
    assert!(alpha_list["agents"]
        .as_array()
        .unwrap()
        .iter()
        .any(|agent| agent["name"] == agent_id));
    assert!(!alpha_list["available_tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tool| tool == "spawn_agents"));

    let alpha_get: Value = serde_json::from_str(
        &h.tool(
            &alpha_session,
            "agent_team",
            json!({"action": "get", "name": agent_id}),
        )
        .await,
    )
    .expect("Project PM can inspect the shared definition");
    evidence.record("team.alpha_get_global", alpha_get.clone());
    assert_eq!(alpha_get["agent"]["name"], agent_id);
    assert!(alpha_get["membership"].is_null());

    for (project_session, project_id, task) in [
        (&alpha_session, &alpha, "Review Alpha's requirements"),
        (&beta_session, &beta, "Review Beta's release notes"),
    ] {
        let result = h
            .tool(
                project_session,
                "delegate",
                json!({"agent_name": agent_id, "task": task}),
            )
            .await;
        evidence.record(&format!("team.delegate.{project_id}"), json!(result));
        assert_eq!(result, "done");
    }

    let memberships: Vec<(String, String, String, Option<String>)> = sqlx::query_as(
        "SELECT project_id, agent_id, session_id, manager_agent_id FROM project_team_members WHERE agent_id=? AND role='specialist' ORDER BY project_id",
    )
    .bind(&agent_id)
    .fetch_all(h.state.pool().as_ref())
    .await
    .expect("Project-scoped global agent sessions");
    evidence.record("team.global_memberships", json!(memberships));
    assert_eq!(memberships.len(), 2);
    assert!(memberships
        .iter()
        .all(|(_, agent, session, manager)| agent == &agent_id
            && session.starts_with("project-agent-")
            && manager.as_deref() == Some("rex")));
    let alpha_member = memberships
        .iter()
        .find(|member| member.0 == alpha)
        .expect("Alpha membership");
    let beta_member = memberships
        .iter()
        .find(|member| member.0 == beta)
        .expect("Beta membership");
    assert_ne!(alpha_member.2, beta_member.2);

    let alpha_messages: Vec<String> =
        sqlx::query_scalar("SELECT content FROM messages WHERE conversation_id=? AND role='user'")
            .bind(&alpha_member.2)
            .fetch_all(h.state.pool().as_ref())
            .await
            .expect("Alpha agent session messages");
    let beta_messages: Vec<String> =
        sqlx::query_scalar("SELECT content FROM messages WHERE conversation_id=? AND role='user'")
            .bind(&beta_member.2)
            .fetch_all(h.state.pool().as_ref())
            .await
            .expect("Beta agent session messages");
    assert!(alpha_messages
        .iter()
        .any(|message| message.contains("Review Alpha's requirements")));
    assert!(!alpha_messages
        .iter()
        .any(|message| message.contains("Review Beta's release notes")));
    assert!(beta_messages
        .iter()
        .any(|message| message.contains("Review Beta's release notes")));
    assert!(!beta_messages
        .iter()
        .any(|message| message.contains("Review Alpha's requirements")));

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
