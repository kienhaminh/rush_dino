//! Retired Workflow templates: save and run are refused, saved templates stay
//! readable within their scope.
//!
//! Writes `workflow_templates_*.json` to `$CARGO_TARGET_TMPDIR`.
use serde_json::{json, Value};

use crate::support::{server::write_artifact, tool_llm::ToolHarness};

const RETIRED: &str = "Workflow templates ran schemaVersion 3 graphs, which are retired";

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
        "edges": []
    })
}

fn tool_json(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|_| panic!("expected JSON tool result, got {text}"))
}

async fn operator_id(h: &ToolHarness) -> String {
    sqlx::query_scalar("SELECT operator_id FROM operator WHERE singleton = 1")
        .fetch_one(h.state.pool().as_ref())
        .await
        .expect("operator ID")
}

/// Inserts a template saved before retirement, one row per graph revision.
async fn insert_template(
    h: &ToolHarness,
    template_id: &str,
    (scope_kind, scope_id): (&str, &str),
    name: &str,
    revisions: &[&str],
) {
    let pool = h.state.pool();
    let owner = operator_id(h).await;
    let now = "2026-10-01T00:00:00Z";
    sqlx::query(
        "INSERT INTO workflow_templates (template_id,owner_id,scope_kind,scope_id,name,current_version,created_at,updated_at) \
         VALUES (?,?,?,?,?,?,?,?)",
    )
    .bind(template_id)
    .bind(&owner)
    .bind(scope_kind)
    .bind(scope_id)
    .bind(name)
    .bind(revisions.len() as i64)
    .bind(now)
    .bind(now)
    .execute(pool.as_ref())
    .await
    .expect("insert template");
    for (index, instructions) in revisions.iter().enumerate() {
        sqlx::query(
            "INSERT INTO workflow_template_versions (template_id,owner_id,version,graph_json,input_schema_json,graph_digest,created_at) \
             VALUES (?,?,?,?,?,?,?)",
        )
        .bind(template_id)
        .bind(&owner)
        .bind(index as i64 + 1)
        .bind(graph(instructions).to_string())
        .bind(input_schema().to_string())
        .bind(format!("digest-{index}"))
        .bind(now)
        .execute(pool.as_ref())
        .await
        .expect("insert template version");
    }
}

#[tokio::test]
async fn template_save_and_run_are_refused_as_retired() {
    let home = tempfile::tempdir().expect("temp home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    insert_template(
        &h,
        "tmpl_retired",
        ("operator", &operator_id(&h).await),
        "Research brief",
        &["Write the first brief."],
    )
    .await;

    let save = h
        .tool(
            "desktop",
            "workflow",
            json!({
                "action": "template_save",
                "name": "New brief",
                "expectedVersion": 0,
                "graph": graph("Write a brief."),
                "inputSchema": input_schema()
            }),
        )
        .await;
    assert!(save.contains(RETIRED), "{save}");
    let run = h
        .tool(
            "desktop",
            "workflow",
            json!({
                "action": "template_run",
                "templateId": "tmpl_retired",
                "version": 1,
                "input": {"topic": "battery recycling"}
            }),
        )
        .await;
    assert!(run.contains(RETIRED), "{run}");

    let (save_status, http_save) = h
        .api
        .call(
            reqwest::Method::POST,
            "/api/workflow-templates/commands",
            Some(json!({
                "commandId": "save-http-template",
                "action": "template_save",
                "name": "HTTP brief",
                "expectedVersion": 0,
                "graph": graph("Write the HTTP brief."),
                "inputSchema": input_schema()
            })),
        )
        .await;
    assert_eq!(save_status, reqwest::StatusCode::BAD_REQUEST, "{http_save}");
    assert!(http_save.to_string().contains(RETIRED), "{http_save}");
    let (run_status, http_run) = h
        .api
        .call(
            reqwest::Method::POST,
            "/api/workflow-templates/commands",
            Some(json!({
                "commandId": "run-http-template",
                "action": "template_run",
                "templateId": "tmpl_retired",
                "version": 1,
                "input": {"topic": "satellite internet"}
            })),
        )
        .await;
    assert_eq!(run_status, reqwest::StatusCode::BAD_REQUEST, "{http_run}");
    assert!(http_run.to_string().contains(RETIRED), "{http_run}");

    assert!(
        h.api.get("/api/workflows").await["items"]
            .as_array()
            .unwrap()
            .is_empty(),
        "a refused template run must not admit a Workflow"
    );
    let saved: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM workflow_templates")
        .fetch_one(h.state.pool().as_ref())
        .await
        .expect("count templates");
    assert_eq!(saved, 1, "a refused save must not store a template");

    write_artifact(
        "workflow_templates_retired.json",
        &json!({"toolSave": save, "toolRun": run, "httpSave": http_save, "httpRun": http_run}),
    );
    h.stop().await;
}

#[tokio::test]
async fn saved_templates_stay_readable_within_their_scope() {
    let home = tempfile::tempdir().expect("temp home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let operator = operator_id(&h).await;
    let (alpha, alpha_pm) = h.create_project("Template Alpha").await;
    let (_, beta_pm) = h.create_project("Template Beta").await;
    insert_template(
        &h,
        "tmpl_operator",
        ("operator", &operator),
        "Research brief",
        &["Write the first brief.", "Write the revised brief."],
    )
    .await;
    insert_template(
        &h,
        "tmpl_project",
        ("project", &alpha),
        "Project brief",
        &["Write the Project brief."],
    )
    .await;

    let old = tool_json(
        &h.tool(
            "desktop",
            "workflow",
            json!({"action": "template_get", "templateId": "tmpl_operator", "version": 1}),
        )
        .await,
    );
    assert_eq!(
        old["graph"]["nodes"][0]["instructions"],
        "Write the first brief."
    );
    assert_eq!(old["version"], 1);
    assert_eq!(old["currentVersion"], 2);
    let listed = tool_json(
        &h.tool("desktop", "workflow", json!({"action": "template_list"}))
            .await,
    );
    let items = listed["items"].as_array().expect("template items");
    assert!(
        items
            .iter()
            .any(|item| item["templateId"] == "tmpl_operator" && item["version"] == 2),
        "{listed}"
    );
    assert!(
        !items
            .iter()
            .any(|item| item["templateId"] == "tmpl_project"),
        "the operator list must not include Project templates: {listed}"
    );

    let same_project = tool_json(
        &h.tool(
            &alpha_pm,
            "workflow",
            json!({"action": "template_get", "templateId": "tmpl_project"}),
        )
        .await,
    );
    assert_eq!(same_project["templateId"], "tmpl_project");
    let other_project = h
        .tool(
            &beta_pm,
            "workflow",
            json!({"action": "template_get", "templateId": "tmpl_project"}),
        )
        .await;
    assert!(
        other_project.contains("workflow template not found"),
        "{other_project}"
    );
    let operator_view = h
        .tool(
            "desktop",
            "workflow",
            json!({"action": "template_get", "templateId": "tmpl_project"}),
        )
        .await;
    assert!(
        operator_view.contains("workflow template not found"),
        "{operator_view}"
    );

    let http_list = h.api.get("/api/workflow-templates").await;
    assert!(
        http_list["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["templateId"] == "tmpl_operator"),
        "{http_list}"
    );
    let (status, error) = h
        .api
        .call(
            reqwest::Method::POST,
            "/api/workflow-templates/commands",
            Some(json!({
                "commandId": "invalid-template-version",
                "action": "template_get",
                "templateId": "tmpl_operator",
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

    write_artifact(
        "workflow_templates_scope.json",
        &json!({
            "projectId": alpha,
            "operatorRevision": old,
            "sameProject": same_project,
            "otherProject": other_project,
            "operator": operator_view
        }),
    );
    h.stop().await;
}
