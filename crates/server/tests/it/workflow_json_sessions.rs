//! The Workflow HTTP lifecycle for a Project script Workflow: authenticated
//! create with command replay, admission refusals, revise, start, and the
//! persisted result.
//!
//! Writes the Workflow evidence to `$CARGO_TARGET_TMPDIR/tasks_http.json`.

use std::time::Duration;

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
        config.security.hmac_auth_enabled = true;
        config.commands.process.enabled = true;
        let supervisor = std::env::current_exe()
            .expect("integration test executable")
            .parent()
            .and_then(std::path::Path::parent)
            .expect("Cargo test target directory")
            .join("rushdino-supervisor");
        assert!(
            supervisor.is_file(),
            "build the rushdino-supervisor helper before this test: {}",
            supervisor.display()
        );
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

    async fn wait_for_state(&self, workflow_id: &str, expected: &str) -> Value {
        for _ in 0..300 {
            let detail = self.api.get(&format!("/api/workflows/{workflow_id}")).await;
            if detail["state"] == expected {
                return detail;
            }
            assert!(
                !matches!(
                    detail["state"].as_str(),
                    Some("failed" | "cancelled" | "unknown")
                ),
                "Workflow ended before {expected}: {detail}"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("Workflow {workflow_id} never reached {expected}");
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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tasks_http_create_replay_revise_start_and_persist_result() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().expect("Project workspace");
    let h = Harness::start(home.path()).await;
    let project = h
        .api
        .post(
            "/api/projects",
            json!({"name":"Tasks Project","path":workspace.path()}),
        )
        .await;
    let task = script_graph("Read task evidence");
    let payload = json!({"commandId":"task-create","expectedVersion":0,"projectId":project["id"],"graph":task});
    let unauth = reqwest::Client::new()
        .post(format!("{}/api/workflows", h.api.base))
        .json(&payload)
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), reqwest::StatusCode::UNAUTHORIZED);

    let mut unknown_project = payload.clone();
    unknown_project["projectId"] = json!("missing");
    let (status, error) = h
        .api
        .call(
            reqwest::Method::POST,
            "/api/workflows",
            Some(unknown_project),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::NOT_FOUND, "{error}");
    let mut no_project = payload.clone();
    no_project.as_object_mut().unwrap().remove("projectId");
    let (status, error) = h
        .api
        .call(reqwest::Method::POST, "/api/workflows", Some(no_project))
        .await;
    assert_eq!(status, reqwest::StatusCode::UNPROCESSABLE_ENTITY, "{error}");
    let mut retired = payload.clone();
    retired["commandId"] = json!("task-create-v3");
    retired["graph"] = json!({
        "schemaVersion":3,"objective":"Read task evidence","criteria":[CRITERION],
        "maxConcurrency":1,"input":{},"inputSchema":object_schema(json!({}), &[]),"edges":[],
        "nodes":[{"id":"task","capability":"agent","instructions":"Summarize the evidence.",
            "dependsOn":[],"inputs":[],"outputs":[],"timeoutSeconds":60,"maxAttempts":1,
            "inputSchema":object_schema(json!({}), &[]),
            "outputSchema":object_schema(json!({"summary":{"type":"string"}}), &["summary"])}]
    });
    let (status, error) = h
        .api
        .call(reqwest::Method::POST, "/api/workflows", Some(retired))
        .await;
    assert_eq!(status, reqwest::StatusCode::BAD_REQUEST, "{error}");
    assert!(
        error.to_string().contains("graph_schema_retired"),
        "{error}"
    );

    let created = h.api.post("/api/workflows", payload.clone()).await;
    let work = created["workflowId"].as_str().unwrap();
    assert_eq!(created["state"], "queued");
    assert_eq!(
        h.api.post("/api/workflows", payload.clone()).await["replayed"],
        true
    );
    let mut altered = payload.clone();
    altered["graph"]["objective"] = json!("Changed identity");
    let (status, error) = h
        .api
        .call(reqwest::Method::POST, "/api/workflows", Some(altered))
        .await;
    assert_eq!(status, reqwest::StatusCode::CONFLICT);
    assert_eq!(error["error"], "command_content_conflict");
    let detail = h.api.get(&format!("/api/workflows/{work}")).await;
    assert_eq!(detail["projectId"], project["id"]);
    let admission: String = sqlx::query_scalar("SELECT admission_json FROM works WHERE work_id=?")
        .bind(work)
        .fetch_one(h.state.pool().as_ref())
        .await
        .unwrap();
    assert!(serde_json::from_str::<Value>(&admission).unwrap()["sourceRunId"].is_null());

    let path = format!("/api/workflows/{work}/commands");
    let revise = json!({"action":"revise","commandId":"task-edit","expectedVersion":1,
        "graph":script_graph("Edited task evidence")});
    h.api.post(&path, revise.clone()).await;
    let (status, _) = h
        .api
        .call(
            reqwest::Method::POST,
            &path,
            Some(json!({"action":"start","commandId":"stale","expectedVersion":1})),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::CONFLICT);
    h.api
        .post(
            &path,
            json!({"action":"start","commandId":"task-start","expectedVersion":2}),
        )
        .await;
    let mut active_edit = revise;
    active_edit["commandId"] = json!("active-edit");
    active_edit["expectedVersion"] = json!(3);
    assert_eq!(
        h.api
            .call(reqwest::Method::POST, &path, Some(active_edit))
            .await
            .0,
        reqwest::StatusCode::CONFLICT
    );
    let completed = h.wait_for_state(work, "completed").await;
    assert_eq!(completed["objective"], "Edited task evidence");
    let task_attempt = completed["attempts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["nodeId"] == "task" && a["status"] == "succeeded")
        .unwrap_or_else(|| panic!("no succeeded task attempt: {completed}"));
    assert!(
        task_attempt["output"]
            .as_str()
            .is_some_and(|output| output.contains(EVIDENCE)),
        "{task_attempt}"
    );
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
        &json!({"created":created,"completed":completed,"filtered":filtered}),
    );
    h.stop().await;
}
