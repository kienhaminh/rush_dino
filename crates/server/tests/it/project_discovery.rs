//! Project discovery and Main dispatch keep Main's conversation prompt stable.
use crate::support::{
    project_evidence::{nonempty_string, wait_for_project_results, Evidence},
    tool_llm::ToolHarness,
};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn main_discovers_projects_without_rebinding_its_prompt_epoch() {
    let mut evidence = Evidence::new("dynamic_discovery", "project_discovery::");
    let home = tempfile::tempdir().expect("disposable home");
    let h = ToolHarness::start(home.path(), |_| {}).await;

    let specialist_request = h
        .tool(
            "desktop",
            "spawn_agents",
            json!({
                "name": "billing-reviewer",
                "description": "Reviews billing migrations",
                "system_prompt": "Updated Project billing reviewer instructions.",
                "tools": "read, agent_inbox",
                "inbox_enabled": true,
                "temperament": "diligent"
            }),
        )
        .await;
    let created_specialist: Value = serde_json::from_str(&specialist_request)
        .unwrap_or_else(|_| panic!("specialist creation was not JSON: {specialist_request}"));
    evidence.record("project.specialist.created", created_specialist.clone());
    assert_eq!(
        created_specialist["status"], "created",
        "{created_specialist}"
    );
    let specialist_id = nonempty_string(&created_specialist["agent"], "name");
    let updated_prompt = "Updated Project billing reviewer instructions.";
    h.api.post("/api/sessions/desktop/reset", json!({})).await;
    h.api
        .turn("desktop", "Bind Main before Project creation")
        .await;
    let before = h.api.get("/api/conversations/desktop").await;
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
                "description": "Migrate Cobalt billing to staged checkout"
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

    let after_creation = h.api.get("/api/conversations/desktop").await;
    evidence.record("main.after_project_creation", after_creation.clone());
    assert_eq!(after_creation["epochId"], main_epoch, "{after_creation}");
    assert_eq!(after_creation["pendingChanges"], false, "{after_creation}");

    h.api
        .turn("desktop", "Continue after Project creation")
        .await;
    let after_next_turn = h.api.get("/api/conversations/desktop").await;
    evidence.record("main.after_next_turn", after_next_turn.clone());
    assert_eq!(after_next_turn["epochId"], main_epoch, "{after_next_turn}");
    assert_eq!(
        after_next_turn["pendingChanges"], false,
        "{after_next_turn}"
    );

    let (name_search_text, name_search_request) = h
        .tool_request(
            "desktop",
            "project",
            json!({"action": "search", "query": "uiTO"}),
        )
        .await;
    let project_tool = name_search_request["tools"]
        .as_array()
        .expect("Main tool definitions")
        .iter()
        .find(|tool| tool["function"]["name"] == "project")
        .expect("project tool definition");
    let actions = project_tool["function"]["parameters"]["properties"]["action"]["enum"]
        .as_array()
        .expect("project action enum");
    assert!(
        actions.iter().any(|action| action == "search"),
        "{project_tool}"
    );
    assert_eq!(
        project_tool["function"]["parameters"]["properties"]["query"]["type"], "string",
        "{project_tool}"
    );
    let name_search: Value = serde_json::from_str(&name_search_text)
        .unwrap_or_else(|_| panic!("project name search was not JSON: {name_search_text}"));
    let name_matches = name_search["projects"]
        .as_array()
        .expect("search projects")
        .clone();
    evidence.record("project.search.name", name_search.clone());
    assert_eq!(name_matches.len(), 1, "{name_search}");
    assert_eq!(name_matches[0]["id"], alpha_id, "{name_search}");
    assert!(name_matches[0].get("pmAgentId").is_none());

    let (unicode_search_text, _) = h
        .tool_request(
            "desktop",
            "project",
            json!({"action": "search", "query": "CAFÉ"}),
        )
        .await;
    let unicode_search: Value = serde_json::from_str(&unicode_search_text)
        .unwrap_or_else(|_| panic!("Unicode Project search was not JSON: {unicode_search_text}"));
    evidence.record("project.search.unicode", unicode_search.clone());
    assert_eq!(unicode_search["projects"].as_array().map(Vec::len), Some(1));
    assert_eq!(unicode_search["projects"][0]["id"], beta_id);

    let whitespace_search = h
        .tool(
            "desktop",
            "project",
            json!({"action": "search", "query": "   "}),
        )
        .await;
    evidence.record(
        "project.search.whitespace_rejected",
        json!(whitespace_search),
    );
    assert!(
        whitespace_search.starts_with("[tool_error:project]"),
        "whitespace-only query was not rejected: {whitespace_search}"
    );
    for query in ["Q%ito", "Q_ito"] {
        let (literal_text, _) = h
            .tool_request(
                "desktop",
                "project",
                json!({"action": "search", "query": query}),
            )
            .await;
        let literal_search: Value = serde_json::from_str(&literal_text)
            .unwrap_or_else(|_| panic!("literal Project search was not JSON: {literal_text}"));
        evidence.record(
            "project.search.literal_wildcard_character",
            literal_search.clone(),
        );
        assert_eq!(literal_search["projects"].as_array().map(Vec::len), Some(0));
    }

    let (description_search_text, _) = h
        .tool_request(
            "desktop",
            "project",
            json!({"action": "search", "query": "obalT bill"}),
        )
        .await;
    let description_search: Value =
        serde_json::from_str(&description_search_text).unwrap_or_else(|_| {
            panic!("project description search was not JSON: {description_search_text}")
        });
    evidence.record("project.search.description", description_search.clone());
    assert_eq!(
        description_search["projects"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(description_search["projects"][0]["id"], alpha_id);

    let id_fragment = alpha_id
        .get(5..13)
        .expect("generated Project ID has a stable ASCII fragment");
    let (id_search_text, _) = h
        .tool_request(
            "desktop",
            "project",
            json!({"action": "search", "query": id_fragment}),
        )
        .await;
    let id_search: Value = serde_json::from_str(&id_search_text)
        .unwrap_or_else(|_| panic!("project ID search was not JSON: {id_search_text}"));
    evidence.record("project.search.id", id_search.clone());
    assert_eq!(id_search["projects"].as_array().map(Vec::len), Some(1));
    assert_eq!(id_search["projects"][0]["id"], alpha_id);

    let (list_text, _) = h
        .tool_request("desktop", "project", json!({"action": "list"}))
        .await;
    let listing: Value = serde_json::from_str(&list_text)
        .unwrap_or_else(|_| panic!("project list was not JSON: {list_text}"));
    evidence.record("project.list.compatible", listing.clone());
    let projects = listing["projects"].as_array().expect("listed projects");
    for project_id in [&alpha_id, &beta_id] {
        let item = projects
            .iter()
            .find(|item| item["id"] == project_id.as_str())
            .unwrap_or_else(|| panic!("Project {project_id} missing from {listing}"));
        assert!(item.get("pmAgentId").is_none(), "{item}");
    }

    let task = "Question for the Quito billing project: recommend the next migration step and report back to desktop.";
    let (dispatch_text, _) = h
        .tool_request(
            "desktop",
            "project",
            json!({
                "action": "dispatch",
                "project_id": name_matches[0]["id"],
                "task": task
            }),
        )
        .await;
    let dispatch: Value = serde_json::from_str(&dispatch_text)
        .unwrap_or_else(|_| panic!("Project dispatch was not JSON: {dispatch_text}"));
    evidence.record("project.dispatch.before_main_refresh", dispatch.clone());
    assert_eq!(dispatch["status"], "queued", "{dispatch}");
    assert_eq!(dispatch["projectId"], alpha_id, "{dispatch}");
    let run_id = nonempty_string(&dispatch, "runId");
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
                        && message["content"].as_str().is_some_and(|system| {
                            system.contains(&alpha_id)
                                && system.contains("Choose teammates by the task")
                        })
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
    let coordinator_tools = coordinator_request["tools"]
        .as_array()
        .expect("Project Main tool definitions");
    for name in [
        "spawn_agents",
        "agent_delete",
        "project",
        "session_send",
        "session_manage",
        "cron_manage",
    ] {
        assert!(
            coordinator_tools
                .iter()
                .all(|tool| tool["function"]["name"] != name),
            "Project Main exposed global tool {name}"
        );
    }

    let alpha_session = rushdino_agent::project_requests::project_main_session_id(&alpha_id);
    let inspected = h
        .tool(
            &alpha_session,
            "agent_team",
            json!({"action":"get", "name":specialist_id}),
        )
        .await;
    assert!(
        !inspected.starts_with("[tool_error:"),
        "Project Main could not inspect the team: {inspected}"
    );
    let edit_text = h
        .tool(
            &alpha_session,
            "agent_team",
            json!({"action":"update", "name":specialist_id, "system_prompt":"unapproved edit"}),
        )
        .await;
    assert!(
        edit_text.starts_with("[tool_error:agent_team]"),
        "Project work changed the global team: {edit_text}"
    );
    evidence.record(
        "project.team_read_only",
        json!({"inspection":inspected,"rejectedUpdate":edit_text}),
    );

    let graph = json!({
        "schemaVersion": 2,
        "objective": "Use the Quito Project specialist",
        "criteria": ["The Project specialist completes the assigned step"],
        "maxConcurrency": 1,
        "specs": [],
        "nodes": [{
            "id": "billing-review",
            "capability": "agent",
            "agentId": specialist_id,
            "instructions": "Review the staged billing migration.",
            "dependsOn": [],
            "inputs": [],
            "outputs": [],
            "timeoutSeconds": 60,
            "maxAttempts": 1
        }]
    });
    let workflow_text = h
        .tool(
            &alpha_session,
            "workflow",
            json!({"action": "create", "graph": graph}),
        )
        .await;
    let workflow: Value = serde_json::from_str(&workflow_text)
        .unwrap_or_else(|_| panic!("Project Workflow creation was not JSON: {workflow_text}"));
    evidence.record("project.workflow.created", workflow.clone());
    let workflow_id = nonempty_string(&workflow, "workflowId");
    crate::support::spec_flow::start(&h, &workflow_id).await;
    let workflow_run = crate::support::spec_flow::wait_terminal(&h, &workflow_id).await;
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

    let before_turn = h.api.get("/api/conversations/desktop").await;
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
    let after_turn = h.api.get("/api/conversations/desktop").await;
    assert_eq!(after_turn["epochId"], main_epoch, "{after_turn}");
    assert_eq!(after_turn["pendingChanges"], false, "{after_turn}");

    evidence.snapshot(h.state.pool().as_ref()).await;
    h.stop().await;
}
