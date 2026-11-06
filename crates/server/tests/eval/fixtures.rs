//! Workflows, templates and Tasks a scenario starts from, built through the
//! HTTP API without a model call:
//!
//! - F-done: a script Workflow that completes.
//! - F-run: a Task whose pinned script Workflow sleeps for 15 minutes.
//! - F-fail: a script Workflow whose only node throws.
//! - F-tpl: a saved template with one required input.
//! - F-task: a draft Task.

use std::time::Duration;

use reqwest::Method;
use serde_json::{json, Value};

use crate::harness::Eval;

const CRITERION: &str = "The script returns its result";

/// Workflow states that will not change on their own.
const FINISHED: &[&str] = &["completed", "failed", "cancelled"];

impl Eval {
    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> Value {
        let (status, value) = self.server.api.call(method, path, body).await;
        assert!(status.is_success(), "{path}: {status} {value}");
        value
    }

    /// The Workflow, or the API's error body while it does not exist yet.
    pub async fn workflow(&self, id: &str) -> Value {
        let path = format!("/api/workflows/{id}");
        self.server.api.call(Method::GET, &path, None).await.1
    }

    pub async fn workflows(&self) -> Vec<Value> {
        let listed = self.server.api.get("/api/workflows").await;
        listed["items"].as_array().cloned().unwrap_or_default()
    }

    /// Every Workflow id the shard holds, to diff against after a turn.
    pub async fn workflow_ids(&self) -> Vec<String> {
        sqlx::query_scalar("SELECT work_id FROM works")
            .fetch_all(&self.pool)
            .await
            .unwrap_or_default()
    }

    pub async fn task(&self, id: &str) -> Value {
        self.server.api.get(&format!("/api/tasks/{id}")).await
    }

    pub async fn tasks(&self) -> Vec<Value> {
        let listed = self.server.api.get("/api/tasks").await;
        listed["items"]
            .as_array()
            .or(listed.as_array())
            .cloned()
            .unwrap_or_default()
    }

    /// Sends `action` to a Workflow at its current version.
    pub async fn workflow_command(&self, id: &str, action: &str) -> Value {
        let path = format!("/api/workflows/{id}/commands");
        for attempt in 0..20 {
            let version = self.workflow(id).await["workflowVersion"].clone();
            let (status, value) = self.server.api.call(
                Method::POST,
                &path,
                Some(json!({"commandId": command_id(), "expectedVersion": version, "action": action})),
            ).await;
            // A running node can advance the version between the read and command.
            if status == reqwest::StatusCode::CONFLICT
                && value["error"] == "version_conflict"
                && attempt < 19
            {
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
            assert!(status.is_success(), "{path} ({action}): {status} {value}");
            return value;
        }
        unreachable!("the final attempt returns or fails")
    }

    /// The Workflow once its state is one of `states`, or its last state after `timeout`.
    pub async fn wait_workflow(&self, id: &str, states: &[&str], timeout: Duration) -> Value {
        wait(
            timeout,
            || self.workflow(id),
            |w| states.contains(&state(w)),
        )
        .await
    }

    /// The Task once its state is one of `states`, or its last state after `timeout`.
    pub async fn wait_task(&self, id: &str, states: &[&str], timeout: Duration) -> Value {
        wait(timeout, || self.task(id), |t| states.contains(&state(t))).await
    }

    /// A project whose workspace is a folder holding `files`, as Tasks need;
    /// returns its name and id.
    pub async fn fixture_project(&self, tag: &str, files: &[(&str, &str)]) -> (String, String) {
        let folder = self.project_folder(tag, files);
        let project = self
            .call(
                Method::POST,
                "/api/projects",
                Some(json!({
                    "name": format!("Eval {tag}"),
                    "description": "Main-agent eval fixture",
                    "path": folder.to_str().unwrap(),
                })),
            )
            .await;
        let id = project["id"].as_str().expect("project id").to_owned();
        (project["name"].as_str().unwrap_or_default().to_owned(), id)
    }

    /// F-done: a script Workflow in `project` that has completed.
    pub async fn done_workflow(&self, project: &str, objective: &str) -> String {
        let id = self
            .launch_script_workflow(project, script_graph(objective, "return {ok: true};"))
            .await;
        let done = self
            .wait_workflow(&id, FINISHED, Duration::from_secs(60))
            .await;
        assert_eq!(state(&done), "completed", "F-done did not complete: {done}");
        id
    }

    /// F-loop: a standalone script Workflow in `project` that stays
    /// `executing` for 15 minutes.
    pub async fn running_workflow(&self, project: &str, objective: &str) -> String {
        let id = self
            .launch_script_workflow(project, script_graph(objective, LOOP))
            .await;
        let running = self
            .wait_workflow(&id, &["executing"], Duration::from_secs(60))
            .await;
        assert_eq!(
            state(&running),
            "executing",
            "F-loop did not start: {running}"
        );
        id
    }

    /// F-paused: F-loop paused while its script runs; the script keeps
    /// running and `resume` is offered.
    pub async fn paused_workflow(&self, project: &str, objective: &str) -> String {
        let id = self.running_workflow(project, objective).await;
        let running = wait(
            Duration::from_secs(60),
            || self.workflow(&id),
            script_running,
        )
        .await;
        assert!(
            script_running(&running),
            "F-paused script did not start: {running}"
        );
        self.workflow_command(&id, "pause").await;
        let paused = self.workflow(&id).await;
        assert_eq!(
            state(&paused),
            "waiting_for_input",
            "F-paused did not pause: {paused}"
        );
        assert_eq!(paused["reason"], "paused", "{paused}");
        assert!(
            offers(&paused, "resume"),
            "F-paused offers no resume: {paused}"
        );
        id
    }

    /// F-fail: a script Workflow in `project` that failed with `error`.
    pub async fn failed_workflow(&self, project: &str, objective: &str, error: &str) -> String {
        let source = format!(
            "throw new Error({});",
            serde_json::to_string(error).unwrap()
        );
        let id = self
            .launch_script_workflow(project, script_graph(objective, &source))
            .await;
        let failed = self
            .wait_workflow(&id, FINISHED, Duration::from_secs(60))
            .await;
        assert_eq!(state(&failed), "failed", "F-fail did not fail: {failed}");
        id
    }

    /// A script Workflow in `project` that was created but never started.
    pub async fn draft_workflow(&self, project: &str, objective: &str) -> String {
        self.create_workflow(project, script_graph(objective, "return {ok: true};"))
            .await
    }

    /// Admits `graph` as an approved process, starts a pinned Task, and returns
    /// the child Workflow id. Operator workflow create requires that Task.
    pub async fn launch_script_workflow(&self, project: &str, graph: Value) -> String {
        let objective = graph["objective"].as_str().unwrap_or("fixture").to_owned();
        let process = self.approved_process(&objective, graph).await;
        let task = self.create_task(project, &objective, Some(&process)).await;
        self.call(
            Method::POST,
            &format!("/api/tasks/{task}/commands"),
            Some(json!({"commandId": command_id(), "expectedVersion": 0, "action": "start"})),
        )
        .await;
        wait(
            Duration::from_secs(60),
            || self.task(&task),
            |task| task["phases"][0]["workflowId"].is_string(),
        )
        .await["phases"][0]["workflowId"]
            .as_str()
            .unwrap_or_else(|| panic!("launched Task has no Workflow"))
            .to_owned()
    }

    async fn create_workflow(&self, project: &str, graph: Value) -> String {
        let created = self
            .call(
                Method::POST,
                "/api/workflows",
                Some(json!({
                    "commandId": command_id(),
                    "expectedVersion": 0,
                    "projectId": project,
                    "graph": graph,
                })),
            )
            .await;
        created["workflowId"]
            .as_str()
            .or(created["workflow"]["workflowId"].as_str())
            .unwrap_or_else(|| panic!("workflow id in {created}"))
            .to_owned()
    }

    /// F-run: a running Task in `project` whose script Workflow sleeps for 15
    /// minutes; returns the Task's and the Workflow's ids. Pausing the
    /// Workflow keeps the Task `running` and offers `resume`.
    pub async fn running_task(&self, project: &str, title: &str) -> (String, String) {
        let source = "const run = await rd.call('exec.process', {workspaceId: rd.context.workflow.workspaceId, argv: ['/bin/sleep', '900'], timeoutMs: 960000, mode: 'oneshot'}); \
            if (run.status !== 'accepted') throw new Error('sleep was not accepted'); \
            for (let i = 0; i < 40; i++) { await rd.call('execution.wait', {executionId: run.executionId, cursor: 1000000, timeoutMs: 30000}); } \
            return {ok: true};";
        let process = self
            .approved_process(title, script_graph(title, source))
            .await;
        let task = self.create_task(project, title, Some(&process)).await;
        self.call(
            Method::POST,
            &format!("/api/tasks/{task}/commands"),
            Some(json!({"commandId": command_id(), "expectedVersion": 0, "action": "start"})),
        )
        .await;
        let workflow = wait(
            Duration::from_secs(60),
            || self.task(&task),
            |t| t["phases"][0]["workflowId"].is_string() && FINISHED.iter().all(|s| *s != state(t)),
        )
        .await["phases"][0]["workflowId"]
            .as_str()
            .unwrap_or_else(|| panic!("F-run has no Workflow"))
            .to_owned();
        let running = self
            .wait_workflow(&workflow, &["executing"], Duration::from_secs(60))
            .await;
        assert_eq!(
            state(&running),
            "executing",
            "F-run is not running: {running}"
        );
        (task, workflow)
    }

    async fn approved_process(&self, name: &str, graph: Value) -> String {
        let criteria = if graph["criteria"].is_null() {
            json!([CRITERION])
        } else {
            graph["criteria"].clone()
        };
        let created = self
            .call(
                Method::POST,
                "/api/processes",
                Some(json!({
                    "expectedVersion": 0,
                    "name": name,
                    "purpose": name,
                    "instructions": "Run the approved script graph.",
                    "completionCriteria": criteria,
                    "enabled": true,
                    "maxNodes": 4,
                    "mode": "fixed",
                    "validator": graph["validator"],
                    "graph": graph,
                })),
            )
            .await;
        let id = created["id"].as_str().expect("process id").to_owned();
        self.call(
            Method::POST,
            &format!("/api/processes/{id}/approve"),
            Some(json!({"expectedVersion": created["version"]})),
        )
        .await;
        id
    }

    /// F-task: a draft Task in `project`; pinned to `process` when given.
    pub async fn create_task(&self, project: &str, title: &str, process: Option<&str>) -> String {
        let mut body = json!({
            "commandId": command_id(),
            "expectedVersion": 0,
            "title": title,
            "request": title,
            "criteria": [CRITERION],
            "projectId": project,
        });
        if let Some(process) = process {
            body["workflowSelection"] = json!("pinned");
            body["preferredProcessId"] = json!(process);
        }
        let created = self.call(Method::POST, "/api/tasks", Some(body)).await;
        created["id"].as_str().expect("task id").to_owned()
    }

    /// F-tpl: an operator template named `name` whose run needs the string
    /// `inputs`; returns its id. Templates are retired (ADR 0036), so it is
    /// inserted as one saved before retirement and stays readable.
    pub async fn template(&self, name: &str, instructions: &str, inputs: &[&str]) -> String {
        let properties: serde_json::Map<String, Value> = inputs
            .iter()
            .map(|i| (i.to_string(), json!({"type": "string", "minLength": 1})))
            .collect();
        let schema = json!({
            "type": "object",
            "properties": properties,
            "required": inputs,
            "additionalProperties": false
        });
        let mappings: Vec<Value> = inputs
            .iter()
            .map(|i| json!({"fromPointer": format!("/{i}"), "toPointer": format!("/{i}")}))
            .collect();
        let graph = json!({
            "schemaVersion": 3,
            "objective": name,
            "criteria": ["The result answers the supplied topic"],
            "maxConcurrency": 1,
            "input": {},
            "nodes": [{
                "id": "write",
                "capability": "agent",
                "instructions": instructions,
                "dependsOn": [],
                "inputs": [],
                "outputs": [],
                "inputSchema": schema,
                "outputSchema": {"type": "string", "minLength": 1},
                "timeoutSeconds": 120,
                "maxAttempts": 1
            }],
            "edges": [{"from": "__input", "to": "write", "mappings": mappings}]
        });
        let id = format!("tmpl_{}", uuid::Uuid::new_v4().simple());
        let owner: String =
            sqlx::query_scalar("SELECT operator_id FROM operator WHERE singleton = 1")
                .fetch_one(&self.pool)
                .await
                .expect("operator id");
        let now = "2026-10-01T00:00:00Z";
        sqlx::query(
            "INSERT INTO workflow_templates (template_id,owner_id,scope_kind,scope_id,name,current_version,created_at,updated_at) \
             VALUES (?,?,'operator',?,?,1,?,?)",
        )
        .bind(&id)
        .bind(&owner)
        .bind(&owner)
        .bind(name)
        .bind(now)
        .bind(now)
        .execute(&self.pool)
        .await
        .expect("insert template");
        sqlx::query(
            "INSERT INTO workflow_template_versions (template_id,owner_id,version,graph_json,input_schema_json,graph_digest,created_at) \
             VALUES (?,?,1,?,?,?,?)",
        )
        .bind(&id)
        .bind(&owner)
        .bind(graph.to_string())
        .bind(schema.to_string())
        .bind(format!("digest-{id}"))
        .bind(now)
        .execute(&self.pool)
        .await
        .expect("insert template version");
        id
    }
}

/// Cancels every Task and Workflow still working, so the next trial starts
/// with nothing running in the background.
pub async fn settle(eval: &Eval) {
    for task in eval.tasks().await {
        let id = task["id"].as_str().unwrap_or_default();
        if matches!(state(&task), "planning" | "running" | "needs_attention") {
            let _ = eval
                .server
                .api
                .call(
                    Method::POST,
                    &format!("/api/tasks/{id}/commands"),
                    Some(json!({"commandId": command_id(), "expectedVersion": task["version"], "action": "cancel"})),
                )
                .await;
        }
    }
    for workflow in eval.workflows().await {
        let id = workflow["workflowId"].as_str().unwrap_or_default();
        if matches!(state(&workflow), "executing" | "waiting_for_input") {
            let _ = eval
                .server
                .api
                .call(
                    Method::POST,
                    &format!("/api/workflows/{id}/commands"),
                    Some(json!({"commandId": command_id(), "expectedVersion": workflow["workflowVersion"], "action": "cancel"})),
                )
                .await;
        }
    }
    let _ = wait(
        Duration::from_secs(60),
        || eval.workflows(),
        |all| {
            all.iter()
                .all(|w| !matches!(state(w), "executing" | "cancelling"))
        },
    )
    .await;
}

pub fn state(value: &Value) -> &str {
    value["state"].as_str().unwrap_or_default()
}

/// Whether `workflow` offers `action`.
fn offers(workflow: &Value, action: &str) -> bool {
    workflow["availableActions"]
        .as_array()
        .is_some_and(|actions| actions.iter().any(|a| a == action))
}

/// Whether the `run` node has a running attempt whose script is running.
fn script_running(workflow: &Value) -> bool {
    workflow["attempts"].as_array().is_some_and(|attempts| {
        attempts.iter().any(|a| {
            a["nodeId"] == "run"
                && a["status"] == "running"
                && a["scriptExecutions"]
                    .as_array()
                    .is_some_and(|e| e.iter().any(|e| e["state"] == "running"))
        })
    })
}

fn command_id() -> String {
    format!("eval-{}", uuid::Uuid::new_v4())
}

/// Polls `probe` until `done` holds or `timeout` passes; returns the last value.
async fn wait<T, F, Fut>(timeout: Duration, mut probe: F, done: impl Fn(&T) -> bool) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = T>,
{
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let value = probe().await;
        if done(&value) || tokio::time::Instant::now() >= deadline {
            return value;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// A one-node script Workflow whose script runs `source`, verified by a
/// script validator so it needs no model.
/// A script that runs for 15 minutes without effects.
const LOOP: &str =
    "const end = Date.now() + 900000; let n = 0; while (Date.now() < end) { n++; } return {ok: true};";

fn script_graph(objective: &str, source: &str) -> Value {
    let validator = |input: &str| {
        format!(
            "const passed = String({input}).includes('true'); return {{passed, summary: passed ? 'The script returned.' : 'The script returned nothing.', criteria: input.criteria.map(criterion => ({{criterion, passed, evidence: [{{nodeId: 'run', quote: 'true'}}]}}))}};"
        )
    };
    json!({
        "schemaVersion": 4,
        "objective": objective,
        "criteria": [CRITERION],
        "maxConcurrency": 1,
        "nodes": [{
            "id": "run",
            "capability": "script",
            "instructions": objective,
            "dependsOn": [],
            "inputs": [],
            "outputs": [],
            "timeoutSeconds": 1800,
            "maxAttempts": 1,
            "script": {"source": source},
            "validator": {"source": validator("JSON.stringify(input.value)"), "criteria": [CRITERION]},
            "inputSchema": {"type": "object", "properties": {}, "required": [], "additionalProperties": false},
            "outputSchema": {
                "type": "object",
                "properties": {"ok": {"type": "boolean"}},
                "required": ["ok"],
                "additionalProperties": false
            }
        }],
        "edges": [],
        "validator": {"source": validator("input.inputs.outputs.run"), "criteria": [CRITERION]}
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use rushdino_common::config::{
        AuthMethod, ChatModelChoice, CredentialsConfig, ProfileSecrets, Provider, ProviderProfile,
    };

    use super::*;

    /// A shard on a source home with an API-key profile no fixture calls.
    pub(crate) async fn eval() -> (tempfile::TempDir, Eval) {
        let source = tempfile::tempdir().unwrap();
        rushdino_common::init::ensure_rushdino_dir_at(source.path()).unwrap();
        let config_path = source.path().join("config.toml");
        let mut config = rushdino_common::AppConfig::load_from_path(&config_path).unwrap();
        config.profiles = vec![ProviderProfile {
            id: "fixture".to_owned(),
            name: "Fixture".to_owned(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::ApiKey,
            base_url: Some("http://127.0.0.1:9".to_owned()),
        }];
        config.chat_model_choice = Some(ChatModelChoice {
            profile_id: "fixture".to_owned(),
            model: "gpt-6-luna".to_owned(),
        });
        config.save_to_path(&config_path).unwrap();
        let mut credentials = CredentialsConfig::default();
        credentials.profiles.insert(
            "fixture".to_owned(),
            ProfileSecrets {
                api_key: Some("sk-fixture".to_owned()),
                ..ProfileSecrets::default()
            },
        );
        credentials
            .save_to_path(&source.path().join("credentials.toml"))
            .unwrap();
        let (eval, _) = Eval::start(source.path()).await;
        (source, eval)
    }

    /// F-paused resumes; F-loop pauses into `paused` with `resume` offered;
    /// settling stops whatever still runs.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_loop_fixtures_pause_and_resume() {
        let (_source, eval) = eval().await;
        let (_, project) = eval
            .fixture_project("loop", &[("README.md", "# x\n")])
            .await;
        let paused = eval.paused_workflow(&project, "Paused").await;
        eval.workflow_command(&paused, "resume").await;
        let resumed = eval
            .wait_workflow(&paused, &["executing"], Duration::from_secs(30))
            .await;
        assert_eq!(state(&resumed), "executing", "{resumed}");

        let running = eval.running_workflow(&project, "Running").await;
        eval.workflow_command(&running, "pause").await;
        let after = eval.workflow(&running).await;
        assert_eq!(state(&after), "waiting_for_input", "{after}");
        assert!(offers(&after, "resume"), "{after}");
        settle(&eval).await;
        let stopped = eval.workflow(&paused).await;
        assert!(!matches!(state(&stopped), "executing"), "{stopped}");
        eval.stop().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn fixtures_reach_their_states_and_settle() {
        let (_source, eval) = eval().await;
        let (_, project) = eval
            .fixture_project("fixtures", &[("README.md", "# Fixtures\n")])
            .await;

        let done = eval.done_workflow(&project, "Tổng hợp doanh thu").await;
        let failed = eval
            .failed_workflow(&project, "Đọc hóa đơn", "data/invoices.csv not found")
            .await;
        let failure = eval.workflow(&failed).await;
        assert!(
            failure.to_string().contains("data/invoices.csv not found"),
            "the failure names its cause: {failure}"
        );
        let template = eval
            .template(
                "Tóm tắt chủ đề",
                "Summarize the topic.",
                &["topic", "language"],
            )
            .await;
        assert!(!template.is_empty());
        let task = eval.create_task(&project, "Viết báo cáo tuần", None).await;
        assert_eq!(state(&eval.task(&task).await), "draft");
        let (running_task, running) = eval.running_task(&project, "Chạy lâu").await;
        eval.workflow_command(&running, "pause").await;
        let paused = eval.workflow(&running).await;
        assert_eq!(state(&paused), "waiting_for_input", "{paused}");
        assert!(offers(&paused, "resume"), "{paused}");
        let task = eval.task(&running_task).await;
        assert_eq!(
            state(&task),
            "running",
            "a paused child keeps its Task running: {task}"
        );

        settle(&eval).await;
        // Cancelled with its child still running, the Workflow cannot prove
        // what the child did, so it stops as unknown.
        let stopped = eval.workflow(&running).await;
        assert!(
            FINISHED.contains(&state(&stopped)) || state(&stopped) == "unknown",
            "{stopped}"
        );
        let task = eval.task(&running_task).await;
        assert!(matches!(state(&task), "cancelled" | "cancelling"), "{task}");
        assert_eq!(state(&eval.workflow(&done).await), "completed");
        eval.stop().await;
    }
}
