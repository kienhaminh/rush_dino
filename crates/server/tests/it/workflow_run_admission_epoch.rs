//! A Workflow run binds its Epoch when it is admitted:
//! - Workflow detail has `epochId` right after Start and keeps it through completion;
//! - a scheduled Run started by cron binds its own Epoch while its source stays unbound.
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

use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    init, AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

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

async fn create(api: &Signed, project_id: &str, name: &str) -> Value {
    api.post(
        "/api/workflows",
        json!({"commandId": format!("create-{name}"), "expectedVersion": 0, "projectId": project_id, "graph": graph(name)}),
    )
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn workflow_runs_bind_their_epoch_at_admission() {
    let home = tempfile::tempdir().expect("temp home");
    let workspace = tempfile::tempdir().expect("Project workspace");
    init::ensure_rushdino_dir_at(home.path()).expect("create home");
    let mut config =
        AppConfig::load_from_path(&home.path().join("config.toml")).expect("load config");
    // The Epoch is captured from the agent engine, which needs a provider profile;
    // script nodes never call it.
    config.profiles = vec![ProviderProfile {
        id: "unused".to_owned(),
        name: "unused".to_owned(),
        provider_kind: Provider::Ollama,
        auth_method: AuthMethod::None,
        base_url: Some("http://127.0.0.1:9".to_owned()),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "unused".to_owned(),
        model: "unused".to_owned(),
    });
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

    let target = create(&api, project_id, "target").await;
    let target_id = target["workflowId"]
        .as_str()
        .expect("workflowId")
        .to_owned();
    assert!(
        api.get(&format!("/api/workflows/{target_id}")).await["epochId"].is_null(),
        "a draft has no Epoch"
    );
    api.post(
        &format!("/api/workflows/{target_id}/commands"),
        json!({"action": "start", "commandId": "start-target", "expectedVersion": target["workflowVersion"]}),
    )
    .await;
    let admitted = api.get(&format!("/api/workflows/{target_id}")).await;
    let epoch = admitted["epochId"].clone();
    assert!(epoch.is_string(), "no epochId at admission: {admitted}");
    let completed = api.wait_for_workflow(&target_id, "completed").await;
    assert_eq!(completed["epochId"], epoch, "{completed}");

    let source = create(&api, project_id, "source").await;
    let source_id = source["workflowId"].as_str().unwrap().to_owned();
    let job = api
        .post(
            "/api/cron",
            json!({
                "name": "scheduled source",
                "schedule": {"kind": "at", "run_at": "2099-01-01T00:00:00Z"},
                "target": {"kind": "workflow_run", "workflow_id": source_id},
            }),
        )
        .await;
    let job_id = job["id"]
        .as_str()
        .or_else(|| job["job"]["id"].as_str())
        .expect("cron job id")
        .to_owned();
    let run = api
        .post(&format!("/api/cron/{job_id}/run"), json!({}))
        .await;
    let scheduled_id = run["workflowId"]
        .as_str()
        .unwrap_or_else(|| panic!("scheduled workflowId: {run}"))
        .to_owned();
    let scheduled = api.get(&format!("/api/workflows/{scheduled_id}")).await;
    assert!(scheduled["epochId"].is_string(), "{scheduled}");
    let source_detail = api.get(&format!("/api/workflows/{source_id}")).await;
    assert!(source_detail["epochId"].is_null(), "{source_detail}");

    write_artifact(
        "workflow_run_admission_epoch.json",
        &json!({
            "targetPlan": target_id,
            "epochAtAdmission": epoch,
            "epochAtEnd": completed["epochId"],
            "scheduledPlan": scheduled_id,
            "scheduledEpoch": scheduled["epochId"],
        }),
    );
    if let Some(engine) = state.engine_opt() {
        engine.stop_background_work().await;
    }
    server.stop().await;
}
