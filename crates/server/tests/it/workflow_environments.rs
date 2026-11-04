//! A script Workflow prepares an environment with `environment.create`, checks it with
//! `environment.probe` and hands it back with `environment.release`. Another Workflow cannot
//! probe or release that environment.
//!
//! Writes the Workflow evidence to `$CARGO_TARGET_TMPDIR/workflow_environments_e2e.json`.

use std::{
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use crate::support::{
    self,
    server::write_artifact,
    signed::{OwnedServer, Signed},
};
use rushdino_common::{init, AppConfig, CredentialsConfig};
use serde_json::{json, Value};
use sqlx::Row;

const SECRET: &str = "workflow-environments-secret";
const CRITERION: &str = "The prototype answers";
const FOREIGN_CRITERION: &str = "Another Workflow's environment is refused";
const SPEC: &str = r#"version = 1

[[services]]
name = "web"
run = "exec python3 -m http.server $PORT --bind 127.0.0.1"
ready = { http = "/", timeout_s = 20 }
"#;

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(args)
        .status()
        .expect("git");
    assert!(status.success(), "git {args:?}");
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}

fn validator(node: &str, criterion: &str, condition: &str, quote: &str) -> Value {
    json!({
        "source": format!(
            "const candidate = input.value === undefined ? JSON.parse(input.inputs.outputs['{node}']) : input.value; \
             const passed = {condition}; \
             return {{passed, summary: passed ? 'Checked.' : 'Unexpected: ' + JSON.stringify(candidate), \
             criteria: input.criteria.map(criterion => ({{criterion, passed, evidence: [{{nodeId: '{node}', quote: {quote}}}]}}))}};"
        ),
        "criteria": [criterion]
    })
}

fn graph(
    objective: &str,
    criterion: &str,
    node: &str,
    script: &str,
    output: Value,
    check: Value,
) -> Value {
    json!({
        "schemaVersion": 4,
        "objective": objective,
        "criteria": [criterion],
        "maxConcurrency": 1,
        "nodes": [{
            "id": node,
            "capability": "script",
            "instructions": objective,
            "dependsOn": [], "inputs": [], "outputs": [],
            "timeoutSeconds": 120, "maxAttempts": 1,
            "script": {"source": script},
            "validator": check.clone(),
            "inputSchema": object(json!({}), &[]),
            "outputSchema": output
        }],
        "edges": [],
        "validator": check
    })
}

fn delivery_graph() -> Value {
    let script = "const created = await rd.call('environment.create', {}); \
        if (created.status !== 'succeeded') throw new Error('environment.create: ' + JSON.stringify(created)); \
        const environment = created.data; \
        const probe = await rd.call('environment.probe', {environmentId: environment.id, path: '/'}); \
        if (probe.status !== 'succeeded') throw new Error('environment.probe: ' + JSON.stringify(probe)); \
        const released = await rd.call('environment.release', {environmentId: environment.id, ttlHours: 1}); \
        if (released.status !== 'succeeded') throw new Error('environment.release: ' + JSON.stringify(released)); \
        return {environmentId: environment.id, worktree: environment.worktree, \
          probeEnvironmentId: probe.data.environmentId, status: probe.data.status, body: probe.data.body, \
          stale: probe.data.stale, state: released.data.state, expiresAt: released.data.expiresAt};";
    let text = json!({"type":"string"});
    let output = object(
        json!({"environmentId":text,"worktree":text,"probeEnvironmentId":text,"status":{"type":"integer"},
               "body":text,"stale":{"type":"boolean"},"state":text,"expiresAt":text}),
        &[
            "environmentId",
            "worktree",
            "probeEnvironmentId",
            "status",
            "body",
            "stale",
            "state",
            "expiresAt",
        ],
    );
    let check = validator(
        "deliver",
        CRITERION,
        "candidate.status === 200 && !candidate.stale && candidate.body.includes('hello.txt') && candidate.state === 'stopped'",
        "'stopped'",
    );
    graph(
        "Prepare, probe and release an environment",
        CRITERION,
        "deliver",
        script,
        output,
        check,
    )
}

/// A Workflow that runs `command` on an environment it did not create.
fn foreign_graph(environment: &str, command: &str) -> Value {
    let id = serde_json::to_string(environment).unwrap();
    let script =
        format!("const result = await rd.call('{command}', {{environmentId: {id}}}); return {{status: result.status}};");
    let output = object(json!({"status":{"type":"string"}}), &["status"]);
    let check = validator(
        "foreign",
        FOREIGN_CRITERION,
        "candidate.status === 'succeeded'",
        "'succeeded'",
    );
    graph(
        "Use another Workflow's environment",
        FOREIGN_CRITERION,
        "foreign",
        &script,
        output,
        check,
    )
}

struct Harness {
    api: Signed,
    state: rushdino_server::AppState,
    app_server: OwnedServer,
}

impl Harness {
    async fn start(home: &Path) -> Self {
        init::ensure_rushdino_dir_at(home).expect("home");
        let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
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

    /// Starts an approved fixed Workflow through its Task.
    async fn run(&self, project: &str, graph: Value) -> String {
        let key = uuid::Uuid::new_v4().simple().to_string();
        let criteria = graph["criteria"].clone();
        let process = self.api.post("/api/processes", json!({
            "expectedVersion": 0, "name": format!("Environment {key}"),
            "purpose": "Exercise environment ownership", "instructions": "Run the approved graph",
            "completionCriteria": criteria, "enabled": true, "maxNodes": 1,
            "mode": "fixed", "validator": graph["validator"], "graph": graph
        })).await;
        let process_id = process["id"]
            .as_str()
            .unwrap_or_else(|| panic!("process: {process}"));
        let approved = self
            .api
            .post(
                &format!("/api/processes/{process_id}/approve"),
                json!({"expectedVersion": 1}),
            )
            .await;
        assert_eq!(approved["reviewState"], "approved", "{approved}");
        let task = self
            .api
            .post(
                "/api/tasks",
                json!({
                    "commandId": format!("create-{key}"), "expectedVersion": 0,
                    "title": "Exercise environment ownership", "request": "Run the approved graph",
                    "criteria": criteria, "projectId": project, "workflowSelection": "pinned",
                    "preferredProcessId": process_id
                }),
            )
            .await;
        let task_id = task["id"]
            .as_str()
            .unwrap_or_else(|| panic!("task: {task}"));
        let started = self
            .api
            .post(
                &format!("/api/tasks/{task_id}/commands"),
                json!({
                    "action": "start", "commandId": format!("start-{key}"), "expectedVersion": 0
                }),
            )
            .await;
        assert!(started.get("error").is_none(), "start: {started}");
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let task = self.api.get(&format!("/api/tasks/{task_id}")).await;
                if let Some(id) = task["phases"][0]["workflowId"].as_str() {
                    let (status, _) = self
                        .api
                        .call(reqwest::Method::GET, &format!("/api/workflows/{id}"), None)
                        .await;
                    if status.is_success() {
                        return id.to_owned();
                    }
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("Task Workflow to be created")
    }

    async fn settle(&self, id: &str) -> Value {
        for _ in 0..600 {
            let detail = self.api.get(&format!("/api/workflows/{id}")).await;
            if matches!(
                detail["state"].as_str(),
                Some("completed" | "failed" | "cancelled" | "unknown")
            ) {
                return detail;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("Workflow {id} never settled");
    }

    async fn output(&self, workflow: &str, node: &str) -> Value {
        let row = sqlx::query(
            "SELECT output FROM workflow_attempts WHERE work_id=? AND node_id=? AND status='succeeded' \
             ORDER BY rowid DESC LIMIT 1",
        )
        .bind(workflow)
        .bind(node)
        .fetch_optional(self.state.pool().as_ref())
        .await
        .expect("attempt")
        .unwrap_or_else(|| panic!("no succeeded {node} attempt in {workflow}"));
        serde_json::from_str(&row.get::<String, _>("output")).expect("node output JSON")
    }

    /// Each `rd.call` of the Workflow's scripts: command, status and error code.
    async fn script_calls(&self, workflow: &str) -> Vec<(String, String, Option<String>)> {
        sqlx::query_as(
            "SELECT c.command_id, c.status, c.error_code FROM command_script_calls c \
             JOIN workflow_script_bindings b ON b.execution_id = c.execution_id \
             WHERE b.work_id = ? ORDER BY c.execution_id, c.sequence",
        )
        .bind(workflow)
        .fetch_all(self.state.pool().as_ref())
        .await
        .expect("script calls")
    }

    async fn stop(mut self) {
        self.state.environments.stop_all().await;
        if let Some(engine) = self.state.engine_opt() {
            engine.stop_background_work().await;
        }
        self.app_server.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn workflows_prepare_probe_and_release_only_their_own_environment() {
    let home = tempfile::tempdir().expect("home");
    // Outside the temp directories, which every shell may write.
    let work = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("projects");
    let repo = work.path().join("shop");
    std::fs::create_dir_all(repo.join(".rushdino")).expect("repo");
    git(&repo, &["init", "--quiet", "-b", "main"]);
    std::fs::write(repo.join("hello.txt"), "hello from main\n").expect("hello");
    std::fs::write(repo.join(".rushdino/environment.toml"), SPEC).expect("spec");
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "--quiet", "-m", "init"]);
    let repo = repo.canonicalize().expect("canonical repo");
    let h = Harness::start(home.path()).await;
    h.state.environments.set_proxy_port(28998);
    let project = h
        .api
        .post("/api/projects", json!({"name":"Shop","path":repo}))
        .await;
    let project = project["id"].as_str().expect("project id").to_owned();

    let delivery = h.run(&project, delivery_graph()).await;
    let detail = h.settle(&delivery).await;
    assert_eq!(detail["state"], "completed", "{detail}");
    let delivered = h.output(&delivery, "deliver").await;
    let id = delivered["environmentId"]
        .as_str()
        .expect("environment id")
        .to_owned();
    let worktree = PathBuf::from(delivered["worktree"].as_str().expect("worktree"));
    assert!(worktree.starts_with(&repo), "{}", worktree.display());
    assert_eq!(delivered["probeEnvironmentId"], id.as_str(), "{delivered}");
    assert_eq!(delivered["status"], 200, "{delivered}");
    assert_eq!(delivered["stale"], false, "{delivered}");
    assert_eq!(delivered["state"], "stopped", "{delivered}");
    let record = h.state.environments.get(&id).await.expect("environment");
    assert_eq!(record.owner.workflow_id.as_deref(), Some(delivery.as_str()));
    assert_eq!(record.owner.node_id.as_deref(), Some("deliver"));
    assert_eq!(record.state.as_str(), "stopped");
    assert!(record.expires_at.is_some());

    let mut refusals = Vec::new();
    for command in ["environment.probe", "environment.release"] {
        let foreign = h.run(&project, foreign_graph(&id, command)).await;
        let refused = h.settle(&foreign).await;
        assert_eq!(refused["state"], "failed", "{command}: {refused}");
        let calls = h.script_calls(&foreign).await;
        assert_eq!(
            calls,
            [(
                command.to_owned(),
                "failed".to_owned(),
                Some("not_found".to_owned())
            )],
            "{command} on another Workflow's environment is refused as not found"
        );
        refusals.push(json!({"command": command, "workflow": refused, "calls": calls}));
    }
    let record = h.state.environments.get(&id).await.expect("environment");
    assert_eq!(
        record.owner.workflow_id.as_deref(),
        Some(delivery.as_str()),
        "a refused Workflow must not take over the environment"
    );

    write_artifact(
        "workflow_environments_e2e.json",
        &json!({"delivered":delivered,"foreign":refusals}),
    );
    h.stop().await;
}
