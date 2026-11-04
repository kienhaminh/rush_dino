//! The operator retires a Spec whose area is gone and can reinstate it.
//! Production `build_app_with_state`, real migrations, HMAC, the Spec routes behind
//! `rushdino project spec` (an agent's call carries its caller token), a recorded LLM
//! at the HTTP seam for the real `write` tool, and schema 4 script Workflows. Evidence
//! goes to `$CARGO_TARGET_TMPDIR/project_spec_retirement/`.
//!
//! Failure modes this guards:
//! - a Spec is retired while a revision awaits approval, or an agent retires it;
//! - an open draft survives retirement and can still be submitted;
//! - a retired Spec stays in refreshed context, accepts a draft, or a new Workflow binds it;
//! - the retired file is missing or writable by an agent, or the live file lingers;
//! - a Workflow admitted before retirement can no longer run;
//! - reinstating does not restore the live file, Project context and Workflow binding.
use crate::support::{
    server::wait_until,
    spec_flow::{approve, graph, wait_terminal, Evidence, LOGIN},
    tool_llm::ToolHarness,
    two_part_workflow::{enable_scripts, slot_blocker_graph, DISPATCH_SLOTS},
};

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

/// Opens or replaces the login draft through the route `rushdino project spec draft` calls.
async fn draft(h: &ToolHarness, project: &str, content: &str) -> (StatusCode, Value) {
    h.api
        .call(
            Method::POST,
            &format!("/api/projects/{project}/specs/login/draft"),
            Some(json!({"content": content})),
        )
        .await
}

/// The error text of a refused response, or the body.
fn error_of(body: &Value) -> String {
    body["error"]
        .as_str()
        .map_or_else(|| body.to_string(), str::to_owned)
}

async fn project_context(h: &ToolHarness, conversation: &str) -> String {
    let (status, body) = h
        .api
        .call(
            Method::POST,
            &format!("/api/sessions/{conversation}/reset"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    super::project_context::system_prompt(h, conversation).await
}

async fn start_task(h: &ToolHarness, project: &str, graph: Value) -> String {
    let key = uuid::Uuid::new_v4().simple().to_string();
    let criteria = graph["criteria"].clone();
    let process = h
        .api
        .post(
            "/api/processes",
            json!({
                "expectedVersion": 0, "name": format!("Spec retirement {key}"),
                "purpose": "Exercise Spec admission", "instructions": "Run the approved graph",
                "completionCriteria": criteria, "enabled": true, "maxNodes": 4,
                "mode": "fixed", "validator": graph["validator"], "graph": graph
            }),
        )
        .await;
    let process_id = process["id"]
        .as_str()
        .unwrap_or_else(|| panic!("process: {process}"));
    let approved = h
        .api
        .post(
            &format!("/api/processes/{process_id}/approve"),
            json!({"expectedVersion": 1}),
        )
        .await;
    assert_eq!(approved["reviewState"], "approved", "{approved}");
    let task = h
        .api
        .post(
            "/api/tasks",
            json!({
                "commandId": format!("create-{key}"), "expectedVersion": 0,
                "title": "Exercise Spec admission", "request": "Run the approved graph",
                "criteria": criteria, "projectId": project, "workflowSelection": "pinned",
                "preferredProcessId": process_id
            }),
        )
        .await;
    let id = task["id"]
        .as_str()
        .unwrap_or_else(|| panic!("task: {task}"))
        .to_owned();
    let started = h
        .api
        .post(
            &format!("/api/tasks/{id}/commands"),
            json!({
                "action": "start", "commandId": format!("start-{key}"), "expectedVersion": 0
            }),
        )
        .await;
    assert!(started.get("error").is_none(), "{started}");
    id
}

async fn admitted_workflow(h: &ToolHarness, task_id: &str) -> String {
    wait_until("Task Workflow admission", || async {
        let task = h.api.get(&format!("/api/tasks/{task_id}")).await;
        assert_ne!(task["state"], "needs_attention", "{task}");
        let id = task["phases"][0]["workflowId"].as_str()?;
        let (status, workflow) = h
            .api
            .call(Method::GET, &format!("/api/workflows/{id}"), None)
            .await;
        (status.is_success() && workflow["state"] != "queued").then(|| id.to_owned())
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn retired_specs_stop_binding_until_reinstated() {
    let mut evidence = Evidence(Vec::new());
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), enable_scripts).await;
    let workspace = tempfile::tempdir().expect("Project workspace");
    let project = h
        .api
        .post(
            "/api/projects",
            json!({"name": "Alpha", "path": workspace.path()}),
        )
        .await;
    let a = project["id"].as_str().expect("Project id").to_owned();
    let conv_a = format!("project-main-{a}");
    let library = home.path().join("projects").join(&a).join("library");
    let live_file = library.join("specs/login.md");
    let retired_file = library.join("specs/retired/login.md");
    let draft_file = library.join("specs/login.draft.md");
    let retire = format!("/api/projects/{a}/specs/login/retire");
    let reinstate = format!("/api/projects/{a}/specs/login/reinstate");
    let bound = json!([{"slug": "login", "revision": 1, "outOfScope": ["AC-3"]}]);

    // One turn opens the Project Main conversation whose context is checked below.
    h.tool(&conv_a, "glob", json!({"pattern": "*.md"})).await;
    approve(&h, &a, &conv_a, LOGIN).await;
    let blocker_task = start_task(&h, &a, slot_blocker_graph()).await;
    let blocker = admitted_workflow(&h, &blocker_task).await;
    wait_until("blockers to hold every slot", || async {
        let workflow = h.api.get(&format!("/api/workflows/{blocker}")).await;
        let running = workflow["attempts"].as_array().map_or(0, |attempts| {
            attempts
                .iter()
                .filter(|attempt| attempt["status"] == "running")
                .count()
        });
        (running == DISPATCH_SLOTS).then_some(())
    })
    .await;
    let admitted_task = start_task(&h, &a, graph(bound.clone())).await;
    let admitted = admitted_workflow(&h, &admitted_task).await;
    let queued = h.api.get(&format!("/api/workflows/{admitted}")).await;
    assert!(
        queued["attempts"].as_array().is_some_and(Vec::is_empty),
        "{queued}"
    );
    assert!(project_context(&h, &conv_a).await.contains("login r1"));

    // Only the operator retires: the same route refuses a call from an agent's shell.
    let agent = rushdino_agent::caller::Caller {
        actor: "rex".into(),
        conversation: Some(conv_a.clone()),
        project: Some(a.clone()),
        ..Default::default()
    };
    let agent = crate::support::caller_token(&h.state, agent);
    let (status, by_agent) = h
        .api
        .call_as(agent.secret(), Method::POST, &retire, json!({}))
        .await;
    evidence.record("agent.retire", by_agent.clone());
    assert!(status.is_client_error(), "{status} {by_agent}");
    assert_eq!(error_of(&by_agent), "operator_only", "{by_agent}");
    assert!(live_file.exists(), "an agent's call retired the Spec");

    // A revision awaiting approval is decided before the Spec can retire.
    let changed = LOGIN.replace("30 minutes", "10 minutes");
    let (status, body) = draft(&h, &a, &changed).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, submitted) = h
        .api
        .call(
            Method::POST,
            &format!("/api/projects/{a}/specs/login/submit"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{submitted}");
    let (status, refused) = h.api.call(Method::POST, &retire, None).await;
    evidence.record("retire.awaiting_approval", refused.clone());
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert!(
        refused.to_string().contains("awaiting approval"),
        "{refused}"
    );
    let revision = submitted["revision"]["id"].as_str().unwrap();
    let (status, _) = h
        .api
        .call(
            Method::POST,
            &format!("/api/projects/{a}/specs/login/revisions/{revision}/decision"),
            Some(json!({"decision": "reject", "note": "Keep 30 minutes."})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    // An open draft is rejected with the Spec.
    let (status, open_draft) = draft(&h, &a, &changed).await;
    assert_eq!(status, StatusCode::OK, "{open_draft}");
    assert!(draft_file.exists());
    let (status, retired) = h.api.call(Method::POST, &retire, None).await;
    evidence.record("retire", retired.clone());
    assert_eq!(status, StatusCode::OK, "{retired}");
    assert!(retired["retiredAt"].is_string(), "{retired}");
    assert!(retired["path"]
        .as_str()
        .unwrap()
        .ends_with("specs/retired/login.md"));
    let closed = retired["revisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == open_draft["revision"]["id"])
        .cloned()
        .unwrap_or_default();
    assert_eq!(closed["state"], "rejected", "{retired}");
    assert!(!draft_file.exists());
    assert!(!live_file.exists());
    assert_eq!(std::fs::read_to_string(&retired_file).unwrap(), LOGIN);

    let (status, again) = h.api.call(Method::POST, &retire, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{again}");

    // Retired: read-only, absent from new context, unbindable, closed to drafts.
    let write = h
        .tool(
            &conv_a,
            "write",
            json!({"path": retired_file.to_str().unwrap(), "content": "AC-1: never expire"}),
        )
        .await;
    let retired_context = project_context(&h, &conv_a).await;
    let (redraft_status, redraft) = draft(&h, &a, &changed).await;
    let retired_task = start_task(&h, &a, graph(bound.clone())).await;
    let new_workflow = wait_until("retired Spec admission refusal", || async {
        let task = h.api.get(&format!("/api/tasks/{retired_task}")).await;
        (task["state"] == "needs_attention").then_some(task)
    })
    .await;
    let listed = h.api.get(&format!("/api/projects/{a}/specs")).await;
    evidence.record(
        "retired",
        json!({"write": write, "context": retired_context, "draft": redraft,
               "workflow": new_workflow, "list": listed}),
    );
    assert!(write.contains("read-only"), "{write}");
    assert_eq!(std::fs::read_to_string(&retired_file).unwrap(), LOGIN);
    assert!(!retired_context.contains("login r1"), "{retired_context}");
    assert!(redraft_status.is_client_error(), "{redraft}");
    assert!(error_of(&redraft).contains("is retired"), "{redraft}");
    assert!(
        new_workflow["reason"]
            .as_str()
            .unwrap_or_default()
            .contains("is retired"),
        "{new_workflow}"
    );
    assert!(listed["items"][0]["retiredAt"].is_string(), "{listed}");

    // A Workflow admitted before retirement keeps its revision and still runs.
    let blocker_state = h.api.get(&format!("/api/tasks/{blocker_task}")).await;
    let (status, cancelled) = h.api.call(Method::POST, &format!("/api/tasks/{blocker_task}/commands"), Some(json!({
        "action": "cancel", "commandId": "release-blocker", "expectedVersion": blocker_state["version"]
    }))).await;
    assert_eq!(status, StatusCode::OK, "{cancelled}");
    let finished = wait_terminal(&h, &admitted).await;
    evidence.record(
        "admitted_before",
        json!({"state": finished["state"], "specs": finished["graph"]["specs"]}),
    );
    assert_eq!(finished["state"], "completed", "{finished}");
    assert_eq!(finished["graph"]["specs"][0]["revision"], 1, "{finished}");

    let (status, reinstated) = h.api.call(Method::POST, &reinstate, None).await;
    evidence.record("reinstate", reinstated.clone());
    assert_eq!(status, StatusCode::OK, "{reinstated}");
    assert!(reinstated["retiredAt"].is_null(), "{reinstated}");
    assert_eq!(std::fs::read_to_string(&live_file).unwrap(), LOGIN);
    assert!(!retired_file.exists());
    assert!(project_context(&h, &conv_a).await.contains("login r1"));
    let rebound_task = start_task(&h, &a, graph(bound)).await;
    let rebound = admitted_workflow(&h, &rebound_task).await;
    evidence.record("reinstate.workflow", json!(rebound));

    evidence.write(
        "project_spec_retirement",
        "project_spec_retirement::retired_specs_stop_binding_until_reinstated",
    );
}
