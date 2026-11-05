//! Task lifecycle guards around the script Workflow runtime: legacy router
//! state is refused, processes need a mode, Project deletion waits for terminal
//! Tasks, and USD budgets are gone.
//!
//! Evidence is written to `$CARGO_TARGET_TMPDIR/project_pm/task_processes/evidence.json`.
use crate::support::{
    project_evidence::Evidence,
    signed::{OwnedServer, Signed},
};
use axum::{extract::State, routing::post, Json, Router};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    init, AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use sqlx::Row;
use std::{path::Path, sync::Arc, time::Duration};
use tokio::sync::Semaphore;

const SECRET: &str = "task-processes-test-secret";
const LEGACY_PLAN_RETIRED: &str =
    "This Task was planned by the retired legacy planner and cannot continue.";

/// Holds every script planner request until the test releases it.
#[derive(Clone)]
struct Mock {
    planner_started: Arc<Semaphore>,
    planner_release: Arc<Semaphore>,
}

impl Default for Mock {
    fn default() -> Self {
        Self {
            planner_started: Arc::new(Semaphore::new(0)),
            planner_release: Arc::new(Semaphore::new(0)),
        }
    }
}

fn sse(content: &str) -> String {
    let chunk = json!({
        "id": "task-process-test",
        "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": content}, "finish_reason": "stop"}]
    });
    let usage = json!({
        "id": "task-process-test",
        "object": "chat.completion.chunk",
        "choices": [],
        "usage": {"prompt_tokens": 100, "completion_tokens": 30, "total_tokens": 130}
    });
    format!("data: {chunk}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

async fn completions(State(mock): State<Mock>, Json(body): Json<Value>) -> String {
    let planner = body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|message| message["content"].as_str())
        .any(|content| content.contains("SCRIPT_WORKFLOW_PLANNER"));
    if planner {
        mock.planner_started.add_permits(1);
        mock.planner_release
            .acquire()
            .await
            .expect("planner release semaphore")
            .forget();
    }
    sse("not a plan")
}

struct Harness {
    api: Signed,
    state: rushdino_server::AppState,
    mock: Mock,
    app_server: OwnedServer,
    llm_server: OwnedServer,
}

impl Harness {
    async fn start(home: &Path) -> Self {
        Self::start_with(home, false).await
    }

    /// Starts with the confined process backend, so Tasks reach the script planner.
    async fn start_with_scripts(home: &Path) -> Self {
        Self::start_with(home, true).await
    }

    async fn start_with(home: &Path, scripts: bool) -> Self {
        init::ensure_rushdino_dir_at(home).expect("initialize temporary runtime home");
        let mock = Mock::default();
        let llm_server = OwnedServer::start(
            Router::new()
                .merge(crate::support::responses_mock::routes(post(completions)))
                .with_state(mock.clone()),
        )
        .await;
        let (mut config, credentials) = fixture_config(home, &llm_server.base);
        if scripts {
            config.commands.process.enabled = true;
            let supervisor = crate::support::supervisor_helper();
            config.commands.process.supervisor_path = Some(supervisor);
        }
        let (app, state) =
            crate::support::build_test_app_with_state(home, config, credentials).await;
        let app_server = OwnedServer::start(app).await;
        let api = Signed::new(app_server.base.clone(), SECRET);
        Self {
            api,
            state,
            mock,
            app_server,
            llm_server,
        }
    }

    async fn project(&self, home: &Path, name: &str) -> String {
        let workspace = home.join(name.replace(' ', "-"));
        std::fs::create_dir_all(&workspace).expect("create Project workspace");
        let project = self
            .api
            .post(
                "/api/projects",
                json!({"name":name,"path":workspace.to_string_lossy()}),
            )
            .await;
        project["id"].as_str().expect("Project ID").to_owned()
    }

    async fn stop(mut self) {
        self.mock.planner_release.add_permits(16);
        if let Some(engine) = self.state.engine_opt() {
            engine.stop_background_work().await;
        }
        self.app_server.stop().await;
        self.llm_server.stop().await;
    }
}

fn fixture_config(home: &Path, llm_base: &str) -> (AppConfig, CredentialsConfig) {
    let mut config =
        AppConfig::load_from_path(&home.join("config.toml")).expect("load temporary config");
    config.profiles = vec![ProviderProfile {
        id: "task-process-mock".to_owned(),
        name: "task-process-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{llm_base}/v1")),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "task-process-mock".to_owned(),
        model: "gpt-4.1".to_owned(),
    });
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "task-process-mock".to_owned(),
        ProfileSecrets {
            api_key: Some("task-process-test-key".to_owned()),
            ..Default::default()
        },
    );
    (config, credentials)
}

/// The Task planner's priced `llm_call` span; spans reach the store asynchronously.
async fn planner_llm_span(state: &rushdino_server::AppState, task_id: &str) -> Value {
    let pool = state.pool();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let row = sqlx::query(
                "SELECT c.prompt_tokens,c.completion_tokens,r.project_id FROM trace_spans c \
                 JOIN trace_spans r ON r.span_id=c.parent_span_id \
                 WHERE c.kind='llm_call' \
                 AND json_extract(c.attributes_json,'$.purpose')='task_planning' \
                 AND json_extract(r.attributes_json,'$.taskId')=? LIMIT 1",
            )
            .bind(task_id)
            .fetch_optional(pool.as_ref())
            .await
            .expect("query planner spans");
            if let Some(row) = row {
                return json!({
                    "promptTokens": row.get::<Option<i64>, _>("prompt_tokens"),
                    "completionTokens": row.get::<Option<i64>, _>("completion_tokens"),
                    "projectId": row.get::<Option<String>, _>("project_id"),
                });
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("Task {task_id} planner call left no task_planning span"))
}

async fn wait_for_task_settlement(api: &Signed, task_id: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let task = api.get(&format!("/api/tasks/{task_id}")).await;
            if matches!(
                task["state"].as_str(),
                Some("completed" | "needs_attention" | "failed" | "cancelled")
            ) {
                return task;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("Task {task_id} did not settle"))
}

#[tokio::test]
async fn task_planned_by_the_legacy_router_needs_attention() {
    let home = tempfile::tempdir().expect("temporary runtime home");
    let harness = Harness::start(home.path()).await;
    let mut evidence = Evidence::new(
        "task_processes_legacy_plan",
        "task_processes::task_planned_by_the_legacy_router_needs_attention",
    );
    let project_id = harness.project(home.path(), "Legacy plan Project").await;
    let task = harness
        .api
        .post(
            "/api/tasks",
            json!({
                "commandId":"legacy-plan-create",
                "expectedVersion":0,
                "title":"legacy planned task",
                "request":"Continue a Task the legacy router planned.",
                "criteria":["The Task stops for attention."],
                "projectId":project_id
            }),
        )
        .await;
    let task_id = task["id"].as_str().expect("Task ID").to_owned();

    // The state a Task planned before ADR 0036 left behind: a phase without a
    // process snapshot and a recorded legacy planner call.
    let pool = harness.state.pool();
    let owner: String = sqlx::query_scalar("SELECT operator_id FROM operator WHERE singleton = 1")
        .fetch_one(pool.as_ref())
        .await
        .expect("operator ID");
    let now = chrono::Utc::now().to_rfc3339();
    let mut tx = pool.begin().await.expect("begin legacy plan");
    sqlx::query(
        "INSERT INTO task_phases (phase_id,owner_id,task_id,ordinal,catalog_snapshot_json,state,created_at,updated_at) \
         VALUES ('legacy-phase',?,?,0,'[]','planning',?,?)",
    )
    .bind(&owner)
    .bind(&task_id)
    .bind(&now)
    .bind(&now)
    .execute(&mut *tx)
    .await
    .expect("insert legacy phase");
    sqlx::query(
        "INSERT INTO task_planner_calls (call_id,owner_id,task_id,phase_id,stage,request_json,planned_tokens,response_text,state,created_at,updated_at) \
         VALUES ('legacy-call',?,?,'legacy-phase','phase_plan','{}',0,'{}','completed',?,?)",
    )
    .bind(&owner)
    .bind(&task_id)
    .bind(&now)
    .bind(&now)
    .execute(&mut *tx)
    .await
    .expect("insert legacy planner call");
    sqlx::query("UPDATE tasks SET state='planning',version=version+1 WHERE task_id=?")
        .bind(&task_id)
        .execute(&mut *tx)
        .await
        .expect("mark the legacy Task planning");
    tx.commit().await.expect("commit legacy plan");

    let attention = wait_for_task_settlement(&harness.api, &task_id).await;
    assert_eq!(attention["state"], "needs_attention", "{attention}");
    assert!(
        attention["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains(LEGACY_PLAN_RETIRED)),
        "{attention}"
    );
    assert!(
        attention["phases"][0]["workflowId"].is_null(),
        "{attention}"
    );
    let batches: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM task_script_batches WHERE phase_id='legacy-phase'",
    )
    .fetch_one(pool.as_ref())
    .await
    .expect("count script batches");
    assert_eq!(batches, 0, "a legacy plan must not start a script batch");
    evidence.record("legacy_plan_needs_attention", json!({"task": attention}));
    evidence.snapshot(pool.as_ref()).await;
    harness.stop().await;
}

#[tokio::test]
async fn process_without_a_mode_is_refused_at_create() {
    let home = tempfile::tempdir().expect("temporary runtime home");
    let harness = Harness::start(home.path()).await;
    let (status, error) = harness
        .api
        .call(
            reqwest::Method::POST,
            "/api/processes",
            Some(json!({
                "expectedVersion": 0,
                "name": "Modeless analysis",
                "purpose": "Route a phase through the legacy planner.",
                "instructions": "Plan the analysis nodes this Task needs.",
                "completionCriteria": ["The scope is clear."],
                "enabled": true,
                "maxNodes": 4
            })),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::BAD_REQUEST, "{error}");
    assert!(
        error
            .to_string()
            .contains("A Workflow process requires the fixed mode."),
        "{error}"
    );
    let processes = harness.api.get("/api/processes").await;
    let listed = processes
        .as_array()
        .or_else(|| processes["items"].as_array())
        .cloned()
        .unwrap_or_default();
    assert!(
        listed.is_empty(),
        "no process is stored or seeded: {processes}"
    );
    harness.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn legacy_process_can_be_converted_and_started_without_losing_history() {
    let home = tempfile::tempdir().expect("temporary runtime home");
    let harness = Harness::start_with_scripts(home.path()).await;
    let mut evidence = Evidence::new(
        "task_processes_legacy_conversion",
        "task_processes::legacy_process_can_be_converted_and_started_without_losing_history",
    );
    let pool = harness.state.pool();
    let owner: String = sqlx::query_scalar("SELECT operator_id FROM operator WHERE singleton = 1")
        .fetch_one(pool.as_ref())
        .await
        .expect("operator ID");
    let timestamp = "2026-01-01T00:00:00Z";
    let legacy = json!({
        "id": "legacy-guided", "version": 1,
        "name": "Legacy research", "purpose": "Investigate the original question.",
        "instructions": "Keep the user's detailed guidance.",
        "completionCriteria": ["Document the findings.", "Cite the evidence."],
        "enabled": true, "maxNodes": 4,
        "createdAt": timestamp, "updatedAt": timestamp
    });
    let legacy_json = legacy.to_string();
    sqlx::query("INSERT INTO process_definitions(owner_id,id,version,created_at,updated_at) VALUES(?,?,1,?,?)")
        .bind(&owner).bind("legacy-guided").bind(timestamp).bind(timestamp)
        .execute(pool.as_ref()).await.expect("seed legacy process");
    sqlx::query("INSERT INTO process_revisions(owner_id,process_id,version,definition_json,created_at) VALUES(?,?,1,?,?)")
        .bind(&owner).bind("legacy-guided").bind(&legacy_json).bind(timestamp)
        .execute(pool.as_ref()).await.expect("seed legacy revision");

    let listed = harness.api.get("/api/processes").await;
    let original = &listed["items"][0];
    for field in [
        "id",
        "name",
        "purpose",
        "instructions",
        "completionCriteria",
        "createdAt",
    ] {
        assert_eq!(original[field], legacy[field], "legacy {field}: {listed}");
    }
    assert!(original.get("mode").is_none(), "{listed}");
    let validator = json!({
        "source": "return {passed: false, summary: 'Pending evidence', criteria: input.criteria.map(criterion => ({criterion, passed: false, evidence: []}))};",
        "criteria": legacy["completionCriteria"]
    });
    let update = |mode: &str| {
        let graph = json!({
            "schemaVersion": 4, "objective": original["purpose"],
            "criteria": original["completionCriteria"], "maxConcurrency": 1, "edges": [],
            "validator": validator,
            "nodes": [{"id": "findings", "capability": "script",
                "instructions": "Record the findings.", "dependsOn": [], "inputs": [],
                "outputs": [], "timeoutSeconds": 60, "maxAttempts": 1,
                "script": {"source": "return {text: 'findings'};"}, "validator": validator,
                "inputSchema": {"type": "object", "properties": {}, "required": [], "additionalProperties": false},
                "outputSchema": {"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"], "additionalProperties": false}}]
        });
        json!({
            "expectedVersion": 1, "name": original["name"], "purpose": original["purpose"],
            "instructions": original["instructions"], "completionCriteria": original["completionCriteria"],
            "enabled": original["enabled"], "maxNodes": original["maxNodes"],
            "mode": mode, "graph": graph, "validator": validator
        })
    };
    // A saved Workflow is a fixed plan; adaptive work is chosen per Task.
    let (status, refused) = harness
        .api
        .call(
            reqwest::Method::PUT,
            "/api/processes/legacy-guided",
            Some(update("adaptive")),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::BAD_REQUEST, "{refused}");
    assert!(
        refused
            .to_string()
            .contains("A saved Workflow is a fixed plan."),
        "{refused}"
    );
    let (status, draft) = harness
        .api
        .call(
            reqwest::Method::PUT,
            "/api/processes/legacy-guided",
            Some(update("fixed")),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::OK, "{draft}");
    for field in [
        "id",
        "name",
        "purpose",
        "instructions",
        "completionCriteria",
        "createdAt",
    ] {
        assert_eq!(draft[field], legacy[field], "converted {field}: {draft}");
    }
    assert_eq!(draft["version"], 2);
    assert_eq!(draft["mode"], "fixed");
    assert_eq!(draft["reviewState"], "draft");
    assert_eq!(draft["validator"], validator);
    let revisions: Vec<(i64, String)> = sqlx::query_as(
        "SELECT version,definition_json FROM process_revisions WHERE owner_id=? AND process_id=? ORDER BY version",
    ).bind(&owner).bind("legacy-guided").fetch_all(pool.as_ref()).await.expect("process history");
    assert_eq!(revisions.len(), 2);
    assert_eq!(revisions[0], (1, legacy_json));
    assert_eq!(revisions[1].0, 2);

    let project_id = harness
        .project(home.path(), "Converted process Project")
        .await;
    let task = harness
        .api
        .post(
            "/api/tasks",
            json!({
                "commandId": "legacy-conversion-create", "expectedVersion": 0,
                "title": "Run converted process", "request": "Investigate the original question.",
                "criteria": ["Document the findings."], "projectId": project_id,
                "workflowSelection": "pinned", "preferredProcessId": "legacy-guided"
            }),
        )
        .await;
    let task_id = task["id"].as_str().expect("Task ID");
    let commands = format!("/api/tasks/{task_id}/commands");
    let (status, refused) = harness
        .api
        .call(
            reqwest::Method::POST,
            &commands,
            Some(json!({
                "commandId": "legacy-draft-start", "expectedVersion": 0, "action": "start"
            })),
        )
        .await;
    assert!(!status.is_success(), "draft must not start: {refused}");
    let approved = harness
        .api
        .post(
            "/api/processes/legacy-guided/approve",
            json!({"expectedVersion": 2}),
        )
        .await;
    assert_eq!(approved["reviewState"], "approved", "{approved}");
    assert_eq!(approved["version"], 2);
    let (status, started) = harness
        .api
        .call(
            reqwest::Method::POST,
            &commands,
            Some(json!({
                "commandId": "legacy-approved-start", "expectedVersion": 0, "action": "start"
            })),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::OK, "{started}");
    let running = harness.api.get(&format!("/api/tasks/{task_id}")).await;
    assert_eq!(
        running["phases"][0]["process"]["id"], "legacy-guided",
        "{running}"
    );
    assert_eq!(running["phases"][0]["process"]["version"], 2, "{running}");
    assert_eq!(
        running["phases"][0]["process"]["reviewState"], "approved",
        "{running}"
    );
    evidence.record(
        "legacy_conversion",
        json!({"original": original, "draft": draft, "approved": approved, "task": running}),
    );
    evidence.snapshot(pool.as_ref()).await;
    harness.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn project_deletion_requires_terminal_tasks_and_keeps_task_history() {
    let home = tempfile::tempdir().expect("temporary runtime home");
    let harness = Harness::start_with_scripts(home.path()).await;
    let mut evidence = Evidence::new(
        "task_processes_project_deletion",
        "task_processes::project_deletion_requires_terminal_tasks_and_keeps_task_history",
    );
    let project_id = harness.project(home.path(), "Task deletion Project").await;
    let task = harness
        .api
        .post(
            "/api/tasks",
            json!({
                "commandId":"delete-task-create",
                "expectedVersion":0,
                "title":"task deletion lifecycle",
                "request":"Hold planning while the Project deletion guard is checked.",
                "criteria":["The request remains recoverable."],
                "projectId":project_id.clone()
            }),
        )
        .await;
    let task_id = task["id"].as_str().expect("Task ID").to_owned();
    harness
        .api
        .post(
            &format!("/api/tasks/{task_id}/commands"),
            json!({"commandId":"delete-task-start","expectedVersion":0,"action":"start"}),
        )
        .await;
    {
        let planner = tokio::time::timeout(
            Duration::from_secs(15),
            harness.mock.planner_started.acquire(),
        )
        .await;
        if let Ok(permit) = planner {
            permit.expect("planner reached provider").forget();
        } else {
            let current = harness.api.get(&format!("/api/tasks/{task_id}")).await;
            panic!("the script planner was never called: {current}");
        }
    }

    let (active_status, active_delete) = harness
        .api
        .call(
            reqwest::Method::DELETE,
            &format!("/api/projects/{project_id}"),
            None,
        )
        .await;
    assert_eq!(
        active_status,
        reqwest::StatusCode::CONFLICT,
        "active Task should block Project deletion: {active_delete}"
    );

    let cancelled = harness
        .api
        .post(
            &format!("/api/tasks/{task_id}/commands"),
            json!({"commandId":"delete-task-cancel","expectedVersion":1,"action":"cancel"}),
        )
        .await;
    assert_eq!(cancelled["state"], "cancelled");
    harness.mock.planner_release.add_permits(1);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let after_planner_response = harness.api.get(&format!("/api/tasks/{task_id}")).await;
    assert_eq!(after_planner_response["state"], "cancelled");
    assert!(after_planner_response["phases"][0]["workflowId"].is_null());
    let planner_span = planner_llm_span(&harness.state, &task_id).await;
    assert_eq!(
        planner_span["projectId"],
        project_id.as_str(),
        "{planner_span}"
    );
    assert!(
        planner_span["promptTokens"].as_i64() > Some(0)
            && planner_span["completionTokens"].as_i64() > Some(0),
        "{planner_span}"
    );

    let (terminal_status, terminal_delete) = harness
        .api
        .call(
            reqwest::Method::DELETE,
            &format!("/api/projects/{project_id}"),
            None,
        )
        .await;
    assert_eq!(
        terminal_status,
        reqwest::StatusCode::OK,
        "terminal Task should permit Project deletion: {terminal_delete}"
    );
    assert_eq!(terminal_delete["ok"], true);
    let retained = harness.api.get(&format!("/api/tasks/{task_id}")).await;
    assert_eq!(retained["state"], "cancelled");
    assert_eq!(retained["projectId"], project_id);
    evidence.record(
        "terminal_project_deleted_history_retained",
        json!({"blockedDelete":active_delete,"deletedProject":terminal_delete,"task":retained}),
    );
    evidence.snapshot(harness.state.pool().as_ref()).await;
    harness.stop().await;
}

#[tokio::test]
async fn task_rejects_usd_budgets_and_carries_no_spend_field() {
    let home = tempfile::tempdir().expect("temporary runtime home");
    let harness = Harness::start(home.path()).await;
    let project_id = harness.project(home.path(), "Task cost Project").await;
    let input = json!({
        "commandId": "cost-create",
        "expectedVersion": 0,
        "title": "repair planner stays invalid",
        "request": "Stop for attention after priced planner calls.",
        "criteria": ["The Task reports what it cost."],
        "projectId": project_id,
    });
    let mut budgeted = input.clone();
    budgeted["commandId"] = json!("cost-budgeted");
    budgeted["budgetUsd"] = json!(2.5);
    let (status, error) = harness
        .api
        .call(reqwest::Method::POST, "/api/tasks", Some(budgeted))
        .await;
    assert!(
        status.is_client_error(),
        "budgets are gone: {status} {error}"
    );

    let task = harness.api.post("/api/tasks", input).await;
    assert!(task.get("budgetUsd").is_none(), "{task}");
    let task_id = task["id"].as_str().expect("Task ID").to_owned();
    let commands = format!("/api/tasks/{task_id}/commands");
    let (status, error) = harness
        .api
        .call(
            reqwest::Method::POST,
            &commands,
            Some(json!({"commandId":"cost-set-budget","expectedVersion":task["version"],"action":"set_budget"})),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::UNPROCESSABLE_ENTITY, "{error}");

    harness
        .api
        .post(
            &commands,
            json!({"commandId":"cost-start","expectedVersion":task["version"],"action":"start"}),
        )
        .await;
    let attention = wait_for_task_settlement(&harness.api, &task_id).await;
    assert_eq!(attention["state"], "needs_attention", "{attention}");
    assert!(attention.get("budgetReached").is_none(), "{attention}");
    assert!(attention.get("spentUsd").is_none(), "{attention}");

    harness.stop().await;
}
