//! A Workflow bound to Specs is admitted only when it covers every criterion of
//! the approved revision. Production `build_app_with_state`, real migrations,
//! HMAC, a recorded LLM at the HTTP seam for the PM, and schema 4 script
//! Workflows. Evidence goes to `$CARGO_TARGET_TMPDIR/project_workflow_specs/`.
//!
//! Failure modes this guards:
//! - a Workflow leaves a Spec criterion uncovered and not marked out of scope;
//! - a Workflow binds a stale or unknown revision, or covers a criterion the
//!   revision does not have;
//! - a Workflow created for a Project loses its Project attribution;
//! - a covering Workflow is refused or does not run to completion;
//! - a scheduled Task loses Project attribution or runs a pinned Workflow whose
//!   Spec revision is no longer approved.
use crate::support::{
    server::wait_until,
    spec_flow::{approve, graph, wait_terminal, Evidence, LOGIN},
    tool_llm::ToolHarness,
    two_part_workflow::enable_scripts,
};

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};

async fn create_project(h: &ToolHarness, home: &std::path::Path, name: &str) -> (String, String) {
    let path = home.join(format!("project-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&path).expect("Project workspace");
    let project = h
        .api
        .post("/api/projects", json!({"name": name, "path": path}))
        .await;
    let id = project["id"]
        .as_str()
        .unwrap_or_else(|| panic!("Project: {project}"))
        .to_owned();
    let conversation = format!("project-main-{id}");
    (id, conversation)
}

async fn approved_process(h: &ToolHarness, graph: Value) -> String {
    let key = uuid::Uuid::new_v4().to_string();
    let criteria = graph["criteria"].clone();
    let process = h
        .api
        .post(
            "/api/processes",
            json!({
                "expectedVersion": 0, "name": format!("Spec admission {key}"),
                "purpose": "Run the Spec-bound graph", "instructions": "Run the fixed graph",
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
    process_id.to_owned()
}

async fn start_task(h: &ToolHarness, project: &str, graph: Value) -> String {
    let key = uuid::Uuid::new_v4().to_string();
    let criteria = graph["criteria"].clone();
    let process_id = approved_process(h, graph).await;
    let task = h
        .api
        .post(
            "/api/tasks",
            json!({
                "commandId": format!("create-{key}"), "expectedVersion": 0,
                "title": "Run the Spec-bound graph", "request": "Run the fixed graph",
                "criteria": criteria, "projectId": project, "workflowSelection": "pinned",
                "preferredProcessId": process_id
            }),
        )
        .await;
    let id = task["id"]
        .as_str()
        .unwrap_or_else(|| panic!("task: {task}"));
    let (status, started) = h
        .api
        .call(
            Method::POST,
            &format!("/api/tasks/{id}/commands"),
            Some(json!({
                "action": "start", "commandId": format!("start-{key}"), "expectedVersion": 0
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{started}");
    id.to_owned()
}

async fn settled_task(h: &ToolHarness, id: &str) -> Value {
    wait_until("Task to settle", || async {
        let task = h.api.get(&format!("/api/tasks/{id}")).await;
        matches!(
            task["state"].as_str(),
            Some("completed" | "needs_attention" | "failed" | "cancelled")
        )
        .then_some(task)
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn refused_project_binding_does_not_create_orphan_workflows() {
    let mut evidence = Evidence(Vec::new());
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), enable_scripts).await;
    let (project, _) = create_project(&h, home.path(), "Alpha").await;
    let (status, unknown) = h.api.call(Method::POST, "/api/tasks", Some(json!({
        "commandId": "missing-project", "expectedVersion": 0,
        "title": "Run the graph", "request": "Run the graph", "criteria": ["The graph runs"],
        "projectId": "missing-project", "workflowSelection": "auto"
    }))).await;
    evidence.record("unknown_project", unknown.clone());
    assert_eq!(status, StatusCode::NOT_FOUND, "{unknown}");
    assert_eq!(unknown["error"], "task_not_found", "{unknown}");
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM works")
        .fetch_one(h.state.pool().as_ref())
        .await
        .expect("Workflow count");
    assert_eq!(count, 0, "refused requests must not persist orphan work");
    let workflows = h
        .api
        .get(&format!("/api/projects/{project}/workflows"))
        .await;
    assert_eq!(workflows["items"].as_array().map(Vec::len), Some(0));
    evidence.write(
        "project_workflow_refused_binding",
        "project_workflow_specs::refused_project_binding_does_not_create_orphan_workflows",
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn plans_cover_their_specs_and_run() {
    let mut evidence = Evidence(Vec::new());
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), enable_scripts).await;
    let (a, conv_a) = create_project(&h, home.path(), "Alpha").await;

    approve(&h, &a, &conv_a, LOGIN).await;

    // Admission refuses a Workflow that does not match the approved revision.
    for (case, specs, expected) in [
        (
            "uncovered",
            json!([{"slug": "login", "revision": 1}]),
            "AC-3 covered by no node",
        ),
        (
            "stale",
            json!([{"slug": "login", "revision": 2}]),
            "approved at r1, not r2",
        ),
        (
            "unknown_criterion",
            json!([{"slug": "login", "revision": 1, "outOfScope": ["AC-3", "AC-9"]}]),
            "has no AC-9",
        ),
        (
            "unknown_spec",
            json!([{"slug": "billing", "revision": 1}]),
            "spec billing has no approved revision",
        ),
    ] {
        let mut candidate = graph(specs);
        if case == "unknown_spec" {
            candidate["nodes"][0]["covers"] = json!(["billing#AC-1"]);
            candidate["nodes"][1]["covers"] = json!(["billing#AC-2"]);
        }
        let task_id = start_task(&h, &a, candidate).await;
        let task = settled_task(&h, &task_id).await;
        assert_eq!(task["state"], "needs_attention", "{case}: {task}");
        let refused = task["reason"].as_str().unwrap_or_default().to_owned();
        evidence.record(&format!("refused.{case}"), json!(refused));
        assert!(refused.contains(expected), "{case}: {refused}");
    }
    let workflows = h.api.get(&format!("/api/projects/{a}/workflows")).await;
    assert_eq!(
        workflows["items"].as_array().map(Vec::len),
        Some(0),
        "{workflows}"
    );

    // A Workflow covering every in-scope criterion is admitted and runs.
    let bound = json!([{"slug": "login", "revision": 1, "outOfScope": ["AC-3"]}]);
    let task_id = start_task(&h, &a, graph(bound)).await;
    let task = settled_task(&h, &task_id).await;
    let workflow_id = task["phases"][0]["workflowId"]
        .as_str()
        .expect("Task Workflow");
    let workflow = wait_terminal(&h, workflow_id).await;
    evidence.record("verified", workflow.clone());
    assert_eq!(workflow["state"], "completed", "{workflow}");
    assert_eq!(workflow["graph"]["specs"][0]["revision"], 1, "{workflow}");
    assert_eq!(task["projectId"], a);
    let binding: (String, Option<String>) =
        sqlx::query_as("SELECT project_id, agent_id FROM work_project_context WHERE work_id=?")
            .bind(workflow_id)
            .fetch_one(h.state.pool().as_ref())
            .await
            .expect("Project binding");
    assert_eq!(binding, (a.clone(), None));
    let workflows = h.api.get(&format!("/api/projects/{a}/workflows")).await;
    assert_eq!(
        workflows["items"].as_array().map(Vec::len),
        Some(1),
        "{workflows}"
    );

    evidence.write(
        "project_workflow_specs",
        "project_workflow_specs::plans_cover_their_specs_and_run",
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scheduled_tasks_refuse_a_stale_spec_revision() {
    let mut evidence = Evidence(Vec::new());
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), enable_scripts).await;
    let (project, conversation) = create_project(&h, home.path(), "Scheduled Spec").await;
    approve(&h, &project, &conversation, LOGIN).await;
    let candidate = graph(json!([{"slug":"login", "revision":1, "outOfScope":["AC-3"]}]));
    let criteria = candidate["criteria"].clone();
    let process = approved_process(&h, candidate).await;
    let job = h.api.post("/api/cron", json!({
        "name":"Scheduled Spec", "enabled":true,
        "schedule":{"kind":"every", "interval_seconds":3600},
        "target":{"kind":"task", "project_id":project, "title":"Scheduled Spec",
            "request":"Run the Spec-bound graph", "criteria":criteria, "workflow_id":process}
    })).await;
    let job_id = job["id"].as_str().unwrap_or_else(|| panic!("job: {job}"));
    approve(
        &h,
        &project,
        &conversation,
        &LOGIN.replace("30 minutes", "15 minutes"),
    )
    .await;
    sqlx::query("UPDATE cron_jobs SET next_run_at=? WHERE id=?")
        .bind((chrono::Utc::now() - chrono::Duration::minutes(1)).to_rfc3339())
        .bind(job_id)
        .execute(h.state.pool().as_ref())
        .await
        .expect("make job due");
    rushdino_server::cron_runtime::tick(&h.state.engine().expect("engine")).await;
    let run = wait_until("scheduled Task receipt", || async {
        let runs = h.api.get(&format!("/api/cron/{job_id}/runs")).await;
        let run = runs["items"].as_array()?.first()?.clone();
        run["taskId"].is_string().then_some(run)
    })
    .await;
    let task = settled_task(&h, run["taskId"].as_str().expect("scheduled Task")).await;
    evidence.record("stale", json!({"run":run, "task":task}));
    assert_eq!(task["projectId"], project, "{task}");
    assert_eq!(task["state"], "needs_attention", "{task}");
    assert!(
        task["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("approved at r2, not r1")),
        "{task}"
    );
    let workflows = h
        .api
        .get(&format!("/api/projects/{project}/workflows"))
        .await;
    assert_eq!(
        workflows["items"].as_array().map(Vec::len),
        Some(0),
        "{workflows}"
    );
    evidence.write(
        "project_workflow_specs_scheduled",
        "project_workflow_specs::scheduled_tasks_refuse_a_stale_spec_revision",
    );
}
