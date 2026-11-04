//! Workflow HTTP admission and compatibility with persisted standalone Workflows.
//!
//! Writes the Workflow evidence to `$CARGO_TARGET_TMPDIR/tasks_http.json`.

use crate::support::{
    self,
    server::write_artifact,
    signed::{OwnedServer, Signed},
};
use rushdino_common::{init, AppConfig, CredentialsConfig};
use serde_json::{json, Value};

const SECRET: &str = "workflow-json-sessions-secret";
const CRITERION: &str = "The evidence is summarized";
const EVIDENCE: &str = "task-evidence-summary";

struct Harness {
    api: Signed,
    state: rushdino_server::AppState,
    app_server: OwnedServer,
}

impl Harness {
    async fn start(home: &std::path::Path) -> Self {
        init::ensure_rushdino_dir_at(home).expect("initialize temporary home");
        let mut config =
            AppConfig::load_from_path(&home.join("config.toml")).expect("load temporary config");
        config.commands.process.enabled = true;
        let supervisor = crate::support::supervisor_helper();
        config.commands.process.supervisor_path = Some(supervisor);
        let credentials = CredentialsConfig {
            api_secret: Some(SECRET.to_owned()),
            ..Default::default()
        };
        let (app, state) = support::build_test_app_with_state(home, config, credentials).await;
        let app_server = OwnedServer::start(app).await;
        let api = Signed::new(app_server.base.clone(), SECRET);
        Self {
            api,
            state,
            app_server,
        }
    }

    async fn stop(mut self) {
        if let Some(engine) = self.state.engine_opt() {
            engine.stop_background_work().await;
        }
        self.app_server.stop().await;
    }
}

fn object_schema(properties: Value, required: &[&str]) -> Value {
    json!({
        "type":"object",
        "properties":properties,
        "required":required,
        "additionalProperties":false
    })
}

fn quote_validator(node: &str) -> Value {
    json!({
        "source": format!(
            "const passed = JSON.stringify(input.value === undefined ? input.inputs.outputs : input.value).includes('{EVIDENCE}'); \
             return {{passed, summary: passed ? 'Evidence was checked.' : 'Evidence is missing.', \
             criteria: input.criteria.map(criterion => ({{criterion, passed, evidence: [{{nodeId: '{node}', quote: '{EVIDENCE}'}}]}}))}};"
        ),
        "criteria": [CRITERION]
    })
}

fn script_graph(objective: &str) -> Value {
    json!({
        "schemaVersion":4,
        "objective":objective,
        "criteria":[CRITERION],
        "maxConcurrency":1,
        "nodes":[{
            "id":"task",
            "capability":"script",
            "instructions":"Summarize the task evidence.",
            "dependsOn":[],
            "inputs":[],
            "outputs":[],
            "timeoutSeconds":60,
            "maxAttempts":1,
            "script":{"source":format!("return {{summary: '{EVIDENCE}'}};")},
            "validator":quote_validator("task"),
            "inputSchema":object_schema(json!({}), &[]),
            "outputSchema":object_schema(json!({"summary":{"type":"string"}}), &["summary"])
        }],
        "edges":[],
        "validator":quote_validator("task")
    })
}

fn graph_digest(graph: &Value) -> String {
    let graph = serde_json::from_value(graph.clone()).unwrap();
    rushdino_common::orchestration::workflow_graph_digest(&graph).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn standalone_workflow_creation_is_refused_with_task_guidance() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let h = Harness::start(home.path()).await;
    let project = h
        .api
        .post(
            "/api/projects",
            json!({"name":"Admission","path":workspace.path()}),
        )
        .await;
    let (status, body) = h
        .api
        .call(
            reqwest::Method::POST,
            "/api/workflows",
            Some(json!({
                "commandId":"standalone-create", "expectedVersion":0,
                "projectId":project["id"], "graph":script_graph("Standalone graph")
            })),
        )
        .await;
    assert!(
        status.is_client_error(),
        "standalone creation must be refused: {status} {body}"
    );
    assert!(
        body.to_string().to_lowercase().contains("task"),
        "refusal must direct the caller to a Task: {body}"
    );
    let workflows = h.api.get("/api/workflows").await;
    assert!(
        workflows["items"].as_array().unwrap().is_empty(),
        "refusal must not persist a Workflow: {workflows}"
    );
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn historical_standalone_workflows_remain_readable() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let h = Harness::start(home.path()).await;
    let project = h
        .api
        .post(
            "/api/projects",
            json!({"name":"History","path":workspace.path()}),
        )
        .await;
    let pool = h.state.pool();
    let owner: String = sqlx::query_scalar("SELECT operator_id FROM operator WHERE singleton=1")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    sqlx::query("INSERT INTO works (work_id,owner_id,command_id,request,objective,criteria_json,admission_json,budget_limits_json,deadline_at,state,reason,work_version,event_cursor,revision_id,created_at,updated_at) VALUES ('legacy-work',?,'legacy-command','Legacy graph','Legacy graph','[]','{}','{}','2099-01-01T00:00:00Z','completed','completed',1,1,'legacy-revision','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')")
        .bind(&owner).execute(pool.as_ref()).await.unwrap();
    let legacy_graph = script_graph("Legacy graph");
    sqlx::query("INSERT INTO workflow_revisions (revision_id,owner_id,work_id,ordinal,graph_json,graph_digest,created_at) VALUES ('legacy-revision',?,'legacy-work',1,?,?,'2026-01-01T00:00:00Z')")
        .bind(&owner).bind(legacy_graph.to_string()).bind(graph_digest(&legacy_graph)).execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO work_project_context (work_id,project_id) VALUES ('legacy-work',?)")
        .bind(project["id"].as_str().unwrap())
        .execute(pool.as_ref())
        .await
        .unwrap();
    let detail = h.api.get("/api/workflows/legacy-work").await;
    assert_eq!(detail["objective"], "Legacy graph", "{detail}");
    assert_eq!(detail["state"], "completed", "{detail}");
    let list = h.api.get("/api/workflows").await;
    assert!(
        list["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["workflowId"] == "legacy-work"),
        "{list}"
    );
    sqlx::query("INSERT INTO works (work_id,owner_id,command_id,request,objective,criteria_json,admission_json,budget_limits_json,deadline_at,state,reason,work_version,event_cursor,revision_id,created_at,updated_at) VALUES ('legacy-draft',?,'draft-command','Legacy draft','Legacy draft','[]','{}','{}','2099-01-01T00:00:00Z','queued','draft',1,1,'draft-revision','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')")
        .bind(&owner).execute(pool.as_ref()).await.unwrap();
    let draft_graph = script_graph("Legacy draft");
    sqlx::query("INSERT INTO workflow_revisions (revision_id,owner_id,work_id,ordinal,graph_json,graph_digest,created_at) VALUES ('draft-revision',?,'legacy-draft',1,?,?,'2026-01-01T00:00:00Z')")
        .bind(&owner).bind(draft_graph.to_string()).bind(graph_digest(&draft_graph)).execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO work_project_context (work_id,project_id) VALUES ('legacy-draft',?)")
        .bind(project["id"].as_str().unwrap())
        .execute(pool.as_ref())
        .await
        .unwrap();
    let (status, body) = h
        .api
        .call(
            reqwest::Method::POST,
            "/api/workflows/legacy-draft/commands",
            Some(json!({"commandId":"legacy-start", "expectedVersion":1, "action":"start"})),
        )
        .await;
    assert!(
        status.is_client_error(),
        "starting a standalone draft must be refused: {status} {body}"
    );
    assert!(
        body.to_string().to_lowercase().contains("task"),
        "refusal must direct the caller to a Task: {body}"
    );
    let draft = h.api.get("/api/workflows/legacy-draft").await;
    assert_eq!(draft["state"], "queued", "{draft}");
    assert_eq!(draft["reason"], "draft", "{draft}");
    h.stop().await;
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct LegacyCreateCommand {
    action: &'static str,
    command_id: &'static str,
    expected_version: u64,
    graph: Option<rushdino_common::orchestration::WorkflowGraph>,
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn legacy_workflow_http_replay_and_revise() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let h = Harness::start(home.path()).await;
    let project = h
        .api
        .post(
            "/api/projects",
            json!({"name":"Legacy project","path":workspace.path()}),
        )
        .await;
    let payload = json!({"commandId":"legacy-create","expectedVersion":0,"projectId":project["id"],"graph":script_graph("Read task evidence")});
    let unauth = reqwest::Client::new()
        .post(format!("{}/api/workflows", h.api.base))
        .json(&payload)
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), reqwest::StatusCode::UNAUTHORIZED);
    let mut invalid = payload.clone();
    invalid.as_object_mut().unwrap().remove("projectId");
    let (status, _) = h
        .api
        .call(reqwest::Method::POST, "/api/workflows", Some(invalid))
        .await;
    assert_eq!(status, reqwest::StatusCode::UNPROCESSABLE_ENTITY);

    let pool = h.state.pool();
    let owner: String = sqlx::query_scalar("SELECT operator_id FROM operator WHERE singleton=1")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    let identity = rushdino_common::orchestration::command_digest(
        "operator_workflow",
        &(&owner, "legacy-create"),
    )
    .unwrap();
    let work = format!("work_{}", &identity[..32]);
    let graph: rushdino_common::orchestration::WorkflowGraph =
        serde_json::from_value(payload["graph"].clone()).unwrap();
    let command = LegacyCreateCommand {
        action: "create",
        command_id: "legacy-create",
        expected_version: 0,
        graph: Some(graph),
    };
    let digest =
        rushdino_common::orchestration::command_digest("work_graph", &(&command, Some("desktop")))
            .unwrap();
    sqlx::query("INSERT INTO works (work_id,owner_id,command_id,request,objective,criteria_json,conversation_id,admission_json,budget_limits_json,deadline_at,state,reason,work_version,event_cursor,revision_id,created_at,updated_at) VALUES (?,?,'legacy-create','Read task evidence','Read task evidence','[]','desktop','{}','{}','2099-01-01T00:00:00Z','queued','draft',1,1,'legacy-http-revision','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')")
        .bind(&work).bind(&owner).execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO workflow_revisions (revision_id,owner_id,work_id,ordinal,graph_json,graph_digest,created_at) VALUES ('legacy-http-revision',?,?,1,?,?,'2026-01-01T00:00:00Z')")
        .bind(&owner).bind(&work).bind(payload["graph"].to_string()).bind(graph_digest(&payload["graph"])).execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO work_project_context (work_id,project_id) VALUES (?,?)")
        .bind(&work)
        .bind(project["id"].as_str().unwrap())
        .execute(pool.as_ref())
        .await
        .unwrap();
    sqlx::query("INSERT INTO work_command_receipts (receipt_id,owner_id,work_id,command_id,operation,payload_digest,verdict,response_json,committed_at) VALUES ('legacy-http-receipt',?,?,'legacy-create','create',?,'accepted',?,'2026-01-01T00:00:00Z')")
        .bind(&owner).bind(&work).bind(digest).bind(json!({"workId":work,"workVersion":1,"state":"queued"}).to_string()).execute(pool.as_ref()).await.unwrap();

    let replay = h.api.post("/api/workflows", payload.clone()).await;
    assert_eq!(replay["workflowId"], work);
    assert_eq!(replay["replayed"], true);
    let mut altered = payload;
    altered["graph"]["objective"] = json!("Changed identity");
    let (status, error) = h
        .api
        .call(reqwest::Method::POST, "/api/workflows", Some(altered))
        .await;
    assert_eq!(status, reqwest::StatusCode::CONFLICT, "{error}");
    assert_eq!(error["error"], "command_content_conflict");
    let path = format!("/api/workflows/{work}/commands");
    h.api.post(&path, json!({"action":"revise","commandId":"legacy-edit","expectedVersion":1,"graph":script_graph("Edited task evidence")})).await;
    let detail = h.api.get(&format!("/api/workflows/{work}")).await;
    assert_eq!(detail["objective"], "Edited task evidence", "{detail}");
    assert_eq!(detail["projectId"], project["id"]);
    let filtered = h
        .api
        .get(&format!(
            "/api/workflows?projectId={}",
            project["id"].as_str().unwrap()
        ))
        .await;
    assert_eq!(filtered["items"][0]["workflowId"], work);
    write_artifact(
        "tasks_http.json",
        &json!({"replay":replay,"detail":detail,"filtered":filtered}),
    );
    h.stop().await;
}
