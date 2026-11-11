//! A Workflow run binds its Epoch when it is admitted:
//! - a Task Workflow has `epochId` when visible and keeps it through completion;
//! - each scheduled Task Workflow binds an Epoch and retains its selected Workflow snapshot.
//!
//! Writes the timeline to `$CARGO_TARGET_TMPDIR/workflow_run_admission_epoch.json`.
//!
//! Failure modes this guards:
//! - the Epoch is bound late or rebound while the Run executes;
//! - scheduled Runs start without an Epoch.
use crate::support::{
    server::write_artifact,
    signed::{OwnedServer, Signed},
};

use axum::{Json, Router, routing::post};
use rushdino_common::{
    AppConfig, CredentialsConfig,
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    init,
};
use serde_json::{Value, json};

const SECRET: &str = "workflow-admission-epoch-secret";
const CRITERION: &str = "The output is written";

fn object_schema(properties: Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": properties, "required": required, "additionalProperties": false})
}

fn validator() -> Value {
    json!({
        "source": "const passed = true; return {passed, summary: 'Written.', criteria: input.criteria.map(criterion => ({criterion, passed, evidence: [{nodeId: 'write', quote: 'admission-output'}]}))};",
        "criteria": [CRITERION]
    })
}

fn graph(name: &str) -> Value {
    json!({
        "schemaVersion": 4,
        "objective": format!("Run the {name} workflow"),
        "criteria": [CRITERION],
        "maxConcurrency": 1,
        "nodes": [{
            "id": "write",
            "capability": "script",
            "instructions": "Write the output.",
            "dependsOn": [], "inputs": [], "outputs": [],
            "timeoutSeconds": 60, "maxAttempts": 1,
            "script": {"source": "return {result: 'admission-output'};"},
            "validator": validator(),
            "inputSchema": object_schema(json!({}), &[]),
            "outputSchema": object_schema(json!({"result": {"type": "string"}}), &["result"])
        }],
        "edges": [],
        "validator": validator()
    })
}

async fn create_process(api: &Signed) -> String {
    let graph = graph("target");
    let process = api
        .post(
            "/api/processes",
            json!({
                "expectedVersion": 0, "name": "Admission epoch process",
                "purpose": "Exercise admission", "instructions": "Run the approved graph",
                "completionCriteria": graph["criteria"], "enabled": true, "maxNodes": 1,
                "mode": "fixed", "validator": graph["validator"], "graph": graph
            }),
        )
        .await;
    let process_id = process["id"]
        .as_str()
        .unwrap_or_else(|| panic!("process: {process}"));
    let approved = api
        .post(
            &format!("/api/processes/{process_id}/approve"),
            json!({"expectedVersion": 1}),
        )
        .await;
    assert_eq!(approved["reviewState"], "approved", "{approved}");
    process_id.to_owned()
}

async fn create_task(api: &Signed, project_id: &str, process_id: &str) -> String {
    let task = api
        .post(
            "/api/tasks",
            json!({
                "commandId": "create-epoch-task", "expectedVersion": 0,
                "title": "Admission epoch", "request": "Run the approved graph",
                "criteria": [CRITERION], "projectId": project_id, "workflowSelection": "pinned",
                "preferredProcessId": process_id
            }),
        )
        .await;
    let task_id = task["id"]
        .as_str()
        .unwrap_or_else(|| panic!("task: {task}"));
    let started = api
        .post(
            &format!("/api/tasks/{task_id}/commands"),
            json!({
                "action": "start", "commandId": "start-epoch-task", "expectedVersion": 0
            }),
        )
        .await;
    assert!(started.get("error").is_none(), "{started}");
    task_id.to_owned()
}

async fn admitted_workflow(
    api: &Signed,
    task_id: &str,
    process_id: &str,
) -> (String, Value, Value) {
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            let task = api.get(&format!("/api/tasks/{task_id}")).await;
            if let Some(id) = task["phases"][0]["workflowId"].as_str() {
                let (status, detail) = api
                    .call(reqwest::Method::GET, &format!("/api/workflows/{id}"), None)
                    .await;
                if status.is_success()
                    && !(detail["state"] == "queued" && detail["reason"] == "draft")
                {
                    assert!(
                        detail["epochId"].is_string(),
                        "no epochId at admission: {detail}"
                    );
                    assert_eq!(task["workflowSelection"], "pinned", "{task}");
                    assert_eq!(task["preferredProcessId"], process_id, "{task}");
                    assert_eq!(task["phases"][0]["process"]["id"], process_id, "{task}");
                    return (id.to_owned(), detail, task["phases"][0]["process"].clone());
                }
            }
            assert_ne!(task["state"], "needs_attention", "{task}");
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("Task Workflow to be admitted")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn workflow_runs_bind_their_epoch_at_admission() {
    let home = tempfile::tempdir().expect("temp home");
    let workspace = tempfile::tempdir().expect("Project workspace");
    init::ensure_rushdino_dir_at(home.path()).expect("create home");
    let mut config =
        AppConfig::load_from_path(&home.path().join("config.toml")).expect("load config");
    // The Epoch is captured from Main's initialized agent engine; script nodes never call it.
    async fn main_reply(Json(body): Json<Value>) -> String {
        let chunk = json!({"choices": [{"index": 0, "delta": {"content": format!("mock:{}", body["model"])}, "finish_reason": "stop"}]});
        format!("data: {chunk}\n\ndata: [DONE]\n\n")
    }
    let upstream = crate::support::signed::serve(
        Router::new().merge(crate::support::responses_mock::routes(post(main_reply))),
    )
    .await;
    config.profiles = vec![ProviderProfile {
        id: "main-openai".to_owned(),
        name: "Main OpenAI".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(format!("{upstream}/v1")),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "main-openai".to_owned(),
        model: "gpt-6.1-terra".to_owned(),
    });
    config.commands.process.enabled = true;
    let supervisor = crate::support::supervisor_helper();
    config.commands.process.supervisor_path = Some(supervisor);
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "main-openai".into(),
        ProfileSecrets {
            api_key: Some("main-openai-test-key".into()),
            ..Default::default()
        },
    );
    let (app, state) =
        crate::support::build_test_app_with_state(home.path(), config, credentials).await;
    let mut server = OwnedServer::start(app).await;
    let api = Signed::new(server.base.clone(), SECRET);
    let project = api
        .post(
            "/api/projects",
            json!({"name": "Admission epoch Project", "path": workspace.path()}),
        )
        .await;
    let project_id = project["id"].as_str().expect("Project ID");

    let process_id = create_process(&api).await;
    let target_task = create_task(&api, project_id, &process_id).await;
    let (target_id, admitted, target_snapshot) =
        admitted_workflow(&api, &target_task, &process_id).await;
    let epoch = admitted["epochId"].clone();
    let completed = api.wait_for_workflow(&target_id, "completed").await;
    assert_eq!(completed["epochId"], epoch, "{completed}");
    let target_after = api.get(&format!("/api/tasks/{target_task}")).await;
    assert_eq!(
        target_after["phases"][0]["process"], target_snapshot,
        "{target_after}"
    );

    let mut scheduled_runs = Vec::new();
    for occurrence in 0..2 {
        let job = api.post("/api/cron", json!({
            "name": format!("scheduled admission {occurrence}"),
            "schedule": {"kind": "at", "run_at": "2099-01-01T00:00:00Z"},
            "target": {"kind": "task", "project_id": project_id, "title": "Scheduled admission",
                "request": "Run the approved graph", "criteria": [CRITERION], "workflow_id": process_id},
        })).await;
        let job_id = job["id"]
            .as_str()
            .unwrap_or_else(|| panic!("cron job: {job}"));
        let run = api
            .post(&format!("/api/cron/{job_id}/run"), json!({}))
            .await;
        let task_id = run["taskId"]
            .as_str()
            .unwrap_or_else(|| panic!("scheduled task: {run}"));
        let (id, admitted, snapshot) = admitted_workflow(&api, task_id, &process_id).await;
        let scheduled_epoch = admitted["epochId"].clone();
        let finished = api.wait_for_workflow(&id, "completed").await;
        assert_eq!(finished["epochId"], scheduled_epoch, "{finished}");
        let task = tokio::time::timeout(std::time::Duration::from_secs(30), async {
            loop {
                let task = api.get(&format!("/api/tasks/{task_id}")).await;
                if matches!(
                    task["state"].as_str(),
                    Some("completed" | "needs_attention" | "cancelled")
                ) {
                    break task;
                }
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("scheduled Task to settle");
        assert_eq!(task["state"], "completed", "{task}");
        assert_eq!(task["phases"][0]["process"], snapshot, "{task}");
        rushdino_server::cron_runtime::tick(&state.engine().expect("engine")).await;
        scheduled_runs
            .push(json!({"taskId": task_id, "workflowId": id, "epochId": scheduled_epoch}));
    }
    assert_ne!(scheduled_runs[0]["taskId"], scheduled_runs[1]["taskId"]);
    assert_ne!(
        scheduled_runs[0]["workflowId"],
        scheduled_runs[1]["workflowId"]
    );

    write_artifact(
        "workflow_run_admission_epoch.json",
        &json!({
            "targetPlan": target_id,
            "epochAtAdmission": epoch,
            "epochAtEnd": completed["epochId"],
            "scheduledRuns": scheduled_runs,
        }),
    );
    if let Some(engine) = state.engine_opt() {
        engine.stop_background_work().await;
    }
    server.stop().await;
}
