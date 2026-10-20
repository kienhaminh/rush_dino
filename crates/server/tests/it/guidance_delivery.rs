//! Approved Guidance reaches every prompt by scope, from the Epoch its run is bound to and in
//! that Epoch's cached system prompt (ADR 0035, #318):
//! - a Project's PM gets that Project's Guidance;
//! - a Workflow node gets global Guidance, and that Project's too when the run is bound to one,
//!   in both node capabilities.
//!
//! Guidance is seeded as active rows in `derived_records`, which is what an approved dream
//! leaves. A PM run needs a legacy PM assignment seeded in SQL and so the in-process
//! [`ToolHarness`]; the dream harness runs the server as a child process.
//!
//! Failure scenarios this E2E guards:
//! - the PM's Epoch holds the Project's Guidance but its prompt leaves it out;
//! - a Workflow node's prompt leaves out the Guidance of its run's Epoch;
//! - a Project-bound Workflow run freezes global Guidance only;
//! - Guidance reaches a node or the PM outside the cached system prompt, or from another
//!   Project.
//!
//! Writes `$CARGO_TARGET_TMPDIR/guidance_delivery.json`.
use reqwest::Method;
use serde_json::{json, Value};

use crate::support::{
    legacy_pm::seed_legacy_request,
    server::write_artifact,
    spec_flow::{start, wait_terminal},
    text_of,
    tool_llm::ToolHarness,
};

const GLOBAL: &str = "When writing summaries, write them in English.";
const ATLAS: &str = "When committing Atlas code, run cargo fmt first.";
const OTHER: &str = "When touching the Borealis map, keep tiles square.";
const SESSION_SYSTEM: &str = "isolated agent session for one persisted Workflow node";
const NODE_SYSTEM: &str = "isolated workflow node";

/// Stores an active Guidance item of `claim_scope` written by the dream of `scope`.
async fn guide(h: &ToolHarness, scope: &str, claim_scope: &str, text: &str) {
    sqlx::query(
        "INSERT INTO derived_records (id,scope,kind,subject,attribute,claim_scope,polarity,\
         target,text,status,version,created_at,updated_at) VALUES (?,?,'guidance','team',?,?,\
         'positive','main',?,'active',1,strftime('%Y-%m-%dT%H:%M:%fZ','now'),\
         strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(scope)
    .bind(text)
    .bind(claim_scope)
    .bind(text)
    .execute(h.state.pool().as_ref())
    .await
    .expect("active Guidance");
}

fn system(request: &Value) -> String {
    text_of(&request["messages"][0])
}

fn outside_system(request: &Value) -> String {
    request["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .skip(1)
        .map(text_of)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The provider request whose last user message is exactly `content`.
fn request_with(h: &ToolHarness, content: &str) -> Value {
    h.requests
        .lock()
        .unwrap()
        .iter()
        .find(|request| {
            request["messages"]
                .as_array()
                .and_then(|messages| messages.iter().rfind(|m| m["role"] == "user"))
                .is_some_and(|last| text_of(last) == content)
        })
        .cloned()
        .unwrap_or_else(|| panic!("no request asked {content}"))
}

/// The node requests of the Workflow whose objective is `objective`.
fn node_requests(h: &ToolHarness, objective: &str) -> Vec<Value> {
    h.requests
        .lock()
        .unwrap()
        .iter()
        .filter(|request| {
            let Some(last) = request["messages"]
                .as_array()
                .and_then(|messages| messages.iter().rfind(|m| m["role"] == "user"))
            else {
                return false;
            };
            serde_json::from_str::<Value>(&text_of(last)).is_ok_and(|input| {
                input["objective"] == objective
                    && !input["instructions"]
                        .as_str()
                        .unwrap_or_default()
                        .starts_with("Evaluate")
            })
        })
        .cloned()
        .collect()
}

fn node(id: &str, capability: &str, agent: Option<&str>) -> Value {
    json!({"id": id, "capability": capability, "agentId": agent,
           "instructions": format!("Write the {id} note."), "dependsOn": [], "inputs": [],
           "outputs": [], "inputSchema": {"type": "object"},
           "outputSchema": {"type": "object", "properties": {"result": {"type": "string"}},
                            "required": ["result"], "additionalProperties": false},
           "timeoutSeconds": 60, "maxAttempts": 1})
}

fn graph(objective: &str) -> Value {
    json!({
        "schemaVersion": 3,
        "objective": objective,
        "criteria": ["The note is written"],
        "maxConcurrency": 1,
        "input": {},
        "inputSchema": {"type": "object"},
        "edges": [],
        "nodes": [
            node("draft", "agent", None),
            node("session", "agent_session", Some("software-engineer")),
        ]
    })
}

/// Creates and starts a Workflow of `objective` from Main, bound to `project` when given, and
/// waits for it to finish.
async fn run_workflow(h: &ToolHarness, objective: &str, project: Option<&str>) -> Value {
    let mut args = json!({"action": "create", "graph": graph(objective)});
    if let Some(project) = project {
        args["projectId"] = json!(project);
    }
    let created = h.tool("desktop", "workflow", args).await;
    let created: Value = serde_json::from_str(&created).unwrap_or_else(|_| panic!("{created}"));
    let id = created["workflowId"].as_str().expect("workflow id");
    start(h, id).await;
    let finished = wait_terminal(h, id).await;
    assert_eq!(finished["state"], "completed", "{finished}");
    finished
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn guidance_reaches_the_pm_and_workflow_nodes_by_scope() {
    let home = tempfile::tempdir().expect("temp home");
    let h = ToolHarness::start(home.path(), |_| {
        rushdino_common::starter_team::seed(home.path()).expect("shared teammates");
    })
    .await;
    // Both node capabilities return their output schema's JSON; the Verifier keeps its default.
    h.llm
        .responder
        .lock()
        .unwrap()
        .replace(std::sync::Arc::new(|body: &Value| {
            let system = system(body);
            let verifying = outside_system(body).contains("Evaluate every success criterion");
            ((system.contains(SESSION_SYSTEM) || system.contains(NODE_SYSTEM)) && !verifying)
                .then(|| json!({"result": "Written."}).to_string())
        }));
    // An agent_session node needs its Project's workspace.
    let atlas_root = home.path().join("atlas");
    std::fs::create_dir_all(&atlas_root).expect("Atlas root");
    let atlas = h
        .api
        .post(
            "/api/projects",
            json!({"name": "Atlas", "path": atlas_root}),
        )
        .await["id"]
        .as_str()
        .expect("Atlas id")
        .to_owned();
    let (borealis, _) = h.create_project("Borealis").await;
    guide(&h, "global", "global", GLOBAL).await;
    guide(&h, &atlas, &format!("project:{atlas}"), ATLAS).await;
    guide(&h, &borealis, &format!("project:{borealis}"), OTHER).await;

    // The PM: its Project's Guidance only, in the system prompt.
    let (_, _, run, message) = seed_legacy_request(&h, &atlas, "atlas").await;
    let task = "Review the Atlas plan";
    sqlx::query("UPDATE agent_messages SET content=?,state='pending' WHERE id=?")
        .bind(task)
        .bind(&message)
        .execute(h.state.pool().as_ref())
        .await
        .expect("admitted legacy task");
    let (status, completed) = h
        .api
        .call(
            Method::GET,
            &format!("/api/runs/{run}/wait?timeoutMs=30000&requireTerminal=true"),
            None,
        )
        .await;
    assert!(status.is_success(), "{completed}");
    assert_eq!(completed["state"], "completed", "{completed}");
    let pm = request_with(&h, task);
    let pm_system = system(&pm);
    assert!(
        pm_system.contains(ATLAS),
        "the PM gets its Project's Guidance: {pm_system}"
    );
    assert!(
        !pm_system.contains(GLOBAL) && !pm_system.contains(OTHER),
        "the PM gets no other Guidance: {pm_system}"
    );
    assert!(!outside_system(&pm).contains(ATLAS), "{pm:#}");

    // Workflow nodes: global Guidance, and the bound Project's.
    run_workflow(&h, "Write the global note", None).await;
    run_workflow(&h, "Write the Atlas note", Some(&atlas)).await;
    let mut nodes = Vec::new();
    for (objective, expected, absent) in [
        ("Write the global note", vec![GLOBAL], vec![ATLAS, OTHER]),
        ("Write the Atlas note", vec![GLOBAL, ATLAS], vec![OTHER]),
    ] {
        let requests = node_requests(&h, objective);
        assert_eq!(
            requests.len(),
            2,
            "both capabilities reach the provider: {requests:#?}"
        );
        for request in &requests {
            let node_system = system(request);
            let capability = if node_system.contains(SESSION_SYSTEM) {
                "agent_session"
            } else {
                "agent"
            };
            for text in &expected {
                assert!(
                    node_system.contains(text),
                    "{objective} {capability} gets {text}: {node_system}"
                );
            }
            for text in &absent {
                assert!(
                    !node_system.contains(text),
                    "{objective} {capability} gets no {text}: {node_system}"
                );
            }
            assert!(
                !outside_system(request).contains(GLOBAL),
                "Guidance stays in the cached system prompt: {request:#}"
            );
            nodes.push(json!({"objective": objective, "capability": capability,
                              "system": node_system}));
        }
    }

    write_artifact(
        "guidance_delivery.json",
        &json!({"pmSystem": pm_system, "nodes": nodes}),
    );
    h.stop().await;
}
