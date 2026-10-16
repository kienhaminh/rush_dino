//! Public Workflow tool behavior for immutable template revisions and scope.
//!
//! Writes `workflow_templates.json` to `$CARGO_TARGET_TMPDIR`.
use serde_json::{json, Value};

use crate::support::{server::write_artifact, tool_llm::ToolHarness};

fn input_schema() -> Value {
    json!({
        "type": "object",
        "properties": {"topic": {"type": "string", "minLength": 1}},
        "required": ["topic"],
        "additionalProperties": false
    })
}

fn graph(instructions: &str) -> Value {
    json!({
        "schemaVersion": 3,
        "objective": "Write a short brief",
        "criteria": ["The brief answers the supplied topic"],
        "maxConcurrency": 1,
        "input": {},
        "nodes": [{
            "id": "write_brief",
            "capability": "agent",
            "instructions": instructions,
            "dependsOn": [],
            "inputs": [],
            "outputs": [],
            "inputSchema": input_schema(),
            "outputSchema": {"type": "string", "minLength": 1},
            "timeoutSeconds": 60,
            "maxAttempts": 1
        }],
        "edges": [{
            "from": "__input",
            "to": "write_brief",
            "mappings": [{"fromPointer": "/topic", "toPointer": "/topic"}]
        }]
    })
}

fn save_args(name: &str, expected_version: u64, graph: Value) -> Value {
    json!({
        "action": "template_save",
        "name": name,
        "expectedVersion": expected_version,
        "graph": graph,
        "inputSchema": input_schema()
    })
}

fn tool_json(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|_| panic!("expected JSON tool result, got {text}"))
}

#[tokio::test]
async fn template_versions_are_immutable_and_runs_bind_the_selected_input() {
    let home = tempfile::tempdir().expect("temp home");
    let h = ToolHarness::start(home.path(), |_| {}).await;

    let first = tool_json(
        &h.tool(
            "desktop",
            "workflow",
            save_args("Research brief", 0, graph("Write the first brief.")),
        )
        .await,
    );
    assert_eq!(first["version"], 1, "{first}");
    let template_id = first["templateId"].as_str().expect("template ID");

    let second = tool_json(
        &h.tool(
            "desktop",
            "workflow",
            save_args("Research brief", 1, graph("Write the revised brief.")),
        )
        .await,
    );
    assert_eq!(second["templateId"], template_id);
    assert_eq!(second["version"], 2);

    let stale = h
        .tool(
            "desktop",
            "workflow",
            save_args(
                "Research brief",
                1,
                graph("This stale edit must not be saved."),
            ),
        )
        .await;
    assert!(
        stale.contains("workflow template version conflict"),
        "expected optimistic version conflict, got {stale}"
    );

    let old = tool_json(
        &h.tool(
            "desktop",
            "workflow",
            json!({"action": "template_get", "templateId": template_id, "version": 1}),
        )
        .await,
    );
    assert_eq!(
        old["graph"]["nodes"][0]["instructions"],
        "Write the first brief."
    );
    assert_eq!(old["currentVersion"], 2);

    let listed = tool_json(
        &h.tool("desktop", "workflow", json!({"action": "template_list"}))
            .await,
    );
    assert!(listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| { item["templateId"] == template_id && item["version"] == 2 }));

    let invalid_input = h
        .tool(
            "desktop",
            "workflow",
            json!({
                "action": "template_run",
                "templateId": template_id,
                "version": 1,
                "input": {"topic": 42}
            }),
        )
        .await;
    assert!(
        invalid_input.contains("invalid_workflow_input"),
        "the input schema should reject a mismatched value: {invalid_input}"
    );
    assert!(
        h.api.get("/api/workflows").await["items"]
            .as_array()
            .unwrap()
            .is_empty(),
        "invalid runtime input must not admit a Workflow"
    );

    let run = tool_json(
        &h.tool(
            "desktop",
            "workflow",
            json!({
                "action": "template_run",
                "templateId": template_id,
                "version": 1,
                "input": {"topic": "battery recycling"}
            }),
        )
        .await,
    );
    assert_eq!(run["templateId"], template_id);
    assert_eq!(run["templateVersion"], 1);
    let workflow_id = run["workflowId"].as_str().expect("Workflow run ID");
    assert_ne!(workflow_id, template_id, "a Run is an independent Workflow");

    let detail = h.api.get(&format!("/api/workflows/{workflow_id}")).await;
    assert_eq!(
        detail["graph"]["nodes"][0]["instructions"],
        "Write the first brief."
    );
    assert_eq!(
        detail["graph"]["input"],
        json!({"topic": "battery recycling"})
    );

    write_artifact(
        "workflow_templates.json",
        &json!({"templateId": template_id, "revisions": [old, second], "run": detail}),
    );
    h.stop().await;
}

#[tokio::test]
async fn project_templates_are_visible_only_to_their_project_authority() {
    let home = tempfile::tempdir().expect("temp home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (alpha, alpha_pm) = h.create_project("Template Alpha").await;
    let (_, beta_pm) = h.create_project("Template Beta").await;

    let saved = tool_json(
        &h.tool(
            &alpha_pm,
            "workflow",
            save_args("Project brief", 0, graph("Write the Project brief.")),
        )
        .await,
    );
    let template_id = saved["templateId"].as_str().expect("template ID");
    let same_project = tool_json(
        &h.tool(
            &alpha_pm,
            "workflow",
            json!({"action": "template_get", "templateId": template_id}),
        )
        .await,
    );
    assert_eq!(same_project["templateId"], template_id);

    let other_project = h
        .tool(
            &beta_pm,
            "workflow",
            json!({"action": "template_get", "templateId": template_id}),
        )
        .await;
    assert!(
        other_project.contains("workflow template not found"),
        "{other_project}"
    );
    let operator = h
        .tool(
            "desktop",
            "workflow",
            json!({"action": "template_get", "templateId": template_id}),
        )
        .await;
    assert!(
        operator.contains("workflow template not found"),
        "{operator}"
    );

    write_artifact(
        "workflow_templates_project_scope.json",
        &json!({"projectId": alpha, "templateId": template_id, "otherProject": other_project, "operator": operator}),
    );
    h.stop().await;
}

#[tokio::test]
async fn authenticated_command_id_replays_the_same_template_run() {
    let home = tempfile::tempdir().expect("temp home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let save_command = json!({
        "commandId": "save-http-template",
        "action": "template_save",
        "name": "HTTP brief",
        "expectedVersion": 0,
        "graph": graph("Write the HTTP brief."),
        "inputSchema": input_schema()
    });
    let saved = h
        .api
        .post("/api/workflow-templates/commands", save_command.clone())
        .await;
    let save_replay = h
        .api
        .post("/api/workflow-templates/commands", save_command.clone())
        .await;
    assert_eq!(
        saved, save_replay,
        "a retried save returns its original receipt"
    );
    let template_id = saved["templateId"].as_str().expect("template ID");

    let (status, error) = h
        .api
        .call(
            reqwest::Method::POST,
            "/api/workflow-templates/commands",
            Some(json!({
                "commandId": "invalid-template-version",
                "action": "template_get",
                "templateId": template_id,
                "version": "latest"
            })),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::BAD_REQUEST, "{error}");

    let (status, error) = h
        .api
        .call(
            reqwest::Method::POST,
            "/api/workflow-templates/commands",
            Some(json!({
                "commandId": "invalid-project-id-type",
                "projectId": 42,
                "action": "template_list"
            })),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::UNPROCESSABLE_ENTITY, "{error}");

    let mut changed_save = save_command;
    changed_save["graph"] = graph("A reused save command cannot change its graph.");
    let (status, error) = h
        .api
        .call(
            reqwest::Method::POST,
            "/api/workflow-templates/commands",
            Some(changed_save),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::CONFLICT, "{error}");
    let command = json!({
        "commandId": "run-http-template",
        "action": "template_run",
        "templateId": template_id,
        "version": 1,
        "input": {"topic": "satellite internet"}
    });
    let first = h
        .api
        .post("/api/workflow-templates/commands", command.clone())
        .await;
    let replay = h
        .api
        .post("/api/workflow-templates/commands", command.clone())
        .await;
    assert_eq!(first["workflowId"], replay["workflowId"]);
    assert_eq!(first["templateVersion"], 1);

    let mut changed_run = command;
    changed_run["input"] = json!({"topic": "a different topic"});
    let (status, error) = h
        .api
        .call(
            reqwest::Method::POST,
            "/api/workflow-templates/commands",
            Some(changed_run),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::CONFLICT, "{error}");

    let budgeted = h
        .api
        .post(
            "/api/workflow-templates/commands",
            json!({
                "commandId": "run-budgeted-template",
                "action": "template_run",
                "templateId": template_id,
                "version": 1,
                "input": {"topic": "budgeted topic"},
                "budgetUsd": 1.25
            }),
        )
        .await;
    let workflow = h
        .api
        .get(&format!(
            "/api/workflows/{}",
            budgeted["workflowId"]
                .as_str()
                .expect("budgeted Workflow ID")
        ))
        .await;
    assert_eq!(workflow["budgetUsd"], 1.25, "{workflow}");
    let (status, error) = h
        .api
        .call(
            reqwest::Method::POST,
            "/api/workflow-templates/commands",
            Some(json!({
                "commandId": "run-negative-budget",
                "action": "template_run",
                "templateId": template_id,
                "version": 1,
                "input": {"topic": "budgeted topic"},
                "budgetUsd": -1
            })),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::BAD_REQUEST, "{error}");

    let list = h.api.get("/api/workflow-templates").await;
    assert!(list["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["templateId"] == template_id));
    write_artifact(
        "workflow_templates_http_replay.json",
        &json!({"templateId": template_id, "first": first, "replay": replay}),
    );
    h.stop().await;
}
