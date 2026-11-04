//! Project discovery and Main dispatch keep Main's conversation prompt stable.
use crate::support::{
    project_evidence::{nonempty_string, wait_for_project_results, Evidence},
    tool_llm::ToolHarness,
    two_part_workflow::{enable_scripts, script_graph, script_node},
};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn main_discovers_projects_without_rebinding_its_prompt_epoch() {
    let mut evidence = Evidence::new("dynamic_discovery", "project_discovery::");
    let home = tempfile::tempdir().expect("disposable home");
    let workspace = tempfile::tempdir().expect("Project workspace");
    let h = ToolHarness::start(home.path(), enable_scripts).await;

    let (status, created_specialist) = h
        .api
        .call(
            Method::POST,
            "/api/agents",
            Some(json!({
                "name": "billing-reviewer",
                "description": "Reviews billing migrations",
                "systemPrompt": "Updated Project billing reviewer instructions.",
                "tools": "read",
                "inboxEnabled": true,
                "temperament": "diligent",
                "create": true
            })),
        )
        .await;
    evidence.record("project.specialist.created", created_specialist.clone());
    assert_eq!(status, StatusCode::OK, "{created_specialist}");
    let specialist_id = nonempty_string(&created_specialist, "id");
    let updated_prompt = "Updated Project billing reviewer instructions.";
    h.api.post("/api/sessions/desktop/reset", json!({})).await;
    h.api
        .turn("desktop", "Bind Main before Project creation")
        .await;
    let before = h.api.get("/api/conversations/desktop?pending=true").await;
    let main_epoch = nonempty_string(&before, "epochId");
    assert_eq!(before["pendingChanges"], false, "{before}");
    evidence.record("main.epoch.bound", before.clone());

    let (status, alpha) = h
        .api
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({
                "name": "Quito Launch",
                "description": "Migrate Cobalt billing to staged checkout",
                "path": workspace.path()
            })),
        )
        .await;
    evidence.record(
        "project.created",
        json!({"status": status.as_u16(), "body": alpha.clone()}),
    );
    assert_eq!(status, StatusCode::CREATED, "{alpha}");
    let alpha_id = nonempty_string(&alpha, "id");
    assert!(alpha["pmAgentId"].is_null(), "{alpha}");

    let (status, beta) = h
        .api
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({
                "name": "Café Ledger",
                "description": "Store last year's usage exports"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{beta}");
    let beta_id = nonempty_string(&beta, "id");
    assert!(beta["pmAgentId"].is_null(), "{beta}");

    let after_creation = h.api.get("/api/conversations/desktop?pending=true").await;
    evidence.record("main.after_project_creation", after_creation.clone());
    assert_eq!(after_creation["epochId"], main_epoch, "{after_creation}");
    assert_eq!(after_creation["pendingChanges"], false, "{after_creation}");

    h.api
        .turn("desktop", "Continue after Project creation")
        .await;
    let after_next_turn = h.api.get("/api/conversations/desktop?pending=true").await;
    evidence.record("main.after_next_turn", after_next_turn.clone());
    assert_eq!(after_next_turn["epochId"], main_epoch, "{after_next_turn}");
    assert_eq!(
        after_next_turn["pendingChanges"], false,
        "{after_next_turn}"
    );

    let listing = h.api.get("/api/projects").await;
    evidence.record("project.list", listing.clone());
    let projects = listing["items"].as_array().expect("listed projects");
    for project_id in [&alpha_id, &beta_id] {
        assert!(
            projects
                .iter()
                .any(|item| item["id"] == project_id.as_str()),
            "Project {project_id} missing from {listing}"
        );
    }

    let task = "Question for the Quito billing project: recommend the next migration step and report back to desktop.";
    let (status, dispatch) = h
        .api
        .call(
            Method::POST,
            "/api/runs",
            Some(json!({"message": task, "conversationId": "desktop", "projectId": alpha_id})),
        )
        .await;
    evidence.record("project.dispatch.before_main_refresh", dispatch.clone());
    assert_eq!(status, StatusCode::OK, "{dispatch}");
    let run_id = nonempty_string(&dispatch, "id");
    let completed = h
        .api
        .get(&format!(
            "/api/runs/{run_id}/wait?timeoutMs=30000&requireTerminal=true"
        ))
        .await;
    evidence.record("project.dispatch.completed", completed.clone());
    assert_eq!(completed["state"], "completed", "{completed}");
    assert!(
        completed["outputText"]
            .as_str()
            .is_some_and(|output| !output.trim().is_empty()),
        "{completed}"
    );
    let delivered = wait_for_project_results(&h.api, std::slice::from_ref(&run_id)).await;
    let receipts: Vec<&Value> = delivered["messages"]
        .as_array()
        .expect("Main messages")
        .iter()
        .filter(|message| {
            message["id"] == format!("project-result-{run_id}") && message["role"] == "assistant"
        })
        .collect();
    evidence.record(
        "project.dispatch.desktop_receipt",
        json!({"runId": run_id, "receipts": receipts}),
    );
    assert_eq!(
        receipts.len(),
        1,
        "Project result missing or duplicated: {delivered}"
    );

    let coordinator_request = h
        .requests
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|request| {
            request["messages"].as_array().is_some_and(|messages| {
                messages.iter().any(|message| {
                    matches!(message["role"].as_str(), Some("system" | "developer"))
                        && message["content"]
                            .as_str()
                            .is_some_and(|system| system.contains(&alpha_id))
                })
            })
        })
        .cloned()
        .expect("recorded Project Main provider request for dispatched task");
    evidence.record(
        "project.main.execution_context",
        coordinator_request.clone(),
    );
    assert!(
        coordinator_request.to_string().contains(&alpha_id),
        "{coordinator_request}"
    );
    assert!(
        coordinator_request.to_string().contains(&specialist_id),
        "{coordinator_request}"
    );
    let graph = script_graph(
        "Use the Quito Project specialist",
        &["The Project specialist completes the assigned step"],
        vec![script_node(
            "billing-review",
            &[],
            "Reviewed the staged billing migration.",
            60,
        )],
    );
    *h.llm.responder.lock().unwrap() = Some(Arc::new(move |request: &Value| {
        request["messages"].as_array().and_then(|messages| {
            messages.iter().any(|message| {
                message["content"].as_str().is_some_and(|content| content.contains("SCRIPT_WORKFLOW_PLANNER"))
            }).then(|| json!({"processId": null, "graph": graph, "reason": "Complete the Project task."}).to_string())
        })
    }));
    let task = h
        .api
        .post(
            "/api/tasks",
            json!({
                "commandId": "quito-specialist-task",
                "expectedVersion": 0,
                "projectId": alpha_id,
                "title": "Review billing migration",
                "request": "Review the staged billing migration.",
                "criteria": ["The Project specialist completes the assigned step"],
                "workflowSelection": "adaptive"
            }),
        )
        .await;
    let task_id = nonempty_string(&task, "id");
    h.api.post(&format!("/api/tasks/{task_id}/commands"), json!({
        "action": "start", "commandId": "start-quito-task", "expectedVersion": task["version"]
    })).await;
    let finished = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let task = h.api.get(&format!("/api/tasks/{task_id}")).await;
            if matches!(
                task["state"].as_str(),
                Some("completed" | "needs_attention" | "failed" | "cancelled")
            ) {
                break task;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("Task settled");
    assert_eq!(finished["state"], "completed", "{finished}");
    let workflow_id = finished["phases"][0]["workflowId"]
        .as_str()
        .expect("Task workflow")
        .to_owned();
    let workflow_run = h.api.get(&format!("/api/workflows/{workflow_id}")).await;
    evidence.record("project.workflow.completed", workflow_run.clone());
    assert_eq!(workflow_run["state"], "completed", "{workflow_run}");
    let workflow_epoch: String =
        sqlx::query_scalar("SELECT epoch_id FROM workflow_run_epochs WHERE workflow_id = ?")
            .bind(&workflow_id)
            .fetch_one(h.state.pool().as_ref())
            .await
            .expect("Workflow run Epoch");
    let agents_json: String =
        sqlx::query_scalar("SELECT agents_json FROM prompt_epochs WHERE id = ?")
            .bind(&workflow_epoch)
            .fetch_one(h.state.pool().as_ref())
            .await
            .expect("Workflow agent snapshot");
    let workflow_agents: Value =
        serde_json::from_str(&agents_json).expect("Workflow Epoch agents JSON");
    evidence.record("project.workflow.agent_snapshot", workflow_agents.clone());
    assert!(
        workflow_agents
            .as_array()
            .is_some_and(|agents| agents.iter().any(|agent| {
                agent["name"] == specialist_id
                    && agent["system_prompt"]
                        .as_str()
                        .is_some_and(|prompt| prompt.contains(updated_prompt))
            })),
        "Workflow run dropped Project agents or their current instructions: {workflow_agents}"
    );

    let before_turn = h.api.get("/api/conversations/desktop?pending=true").await;
    evidence.record("main.before_next_turn", before_turn.clone());
    assert_eq!(before_turn["epochId"], main_epoch, "{before_turn}");
    assert_eq!(before_turn["pendingChanges"], false, "{before_turn}");
    let refresh_turn = "Check Main's Project index on its next turn";
    h.api.turn("desktop", refresh_turn).await;
    let refreshed_request = h
        .requests
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|request| {
            request["messages"].as_array().is_some_and(|messages| {
                messages
                    .iter()
                    .any(|message| message["role"] == "user" && message["content"] == refresh_turn)
            })
        })
        .cloned()
        .expect("recorded refreshed Main request");
    let main_system = refreshed_request["messages"][0]["content"]
        .as_str()
        .expect("refreshed Main system prompt");
    evidence.record(
        "main.next_turn_prompt",
        json!({"epochId": main_epoch, "systemPrompt": main_system}),
    );
    assert!(!main_system.contains(&alpha_id), "{main_system}");
    assert!(
        main_system.contains(&specialist_id),
        "shared agents are indexed in Main: {main_system}"
    );
    let after_turn = h.api.get("/api/conversations/desktop?pending=true").await;
    assert_eq!(after_turn["epochId"], main_epoch, "{after_turn}");
    assert_eq!(after_turn["pendingChanges"], false, "{after_turn}");

    evidence.snapshot(h.state.pool().as_ref()).await;
    h.stop().await;
}
