//! Tasks route through immutable per-phase process snapshots and existing Workflows.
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
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::Semaphore;

const SECRET: &str = "task-processes-test-secret";

#[derive(Clone)]
struct Mock {
    requests: Arc<Mutex<Vec<Value>>>,
    planner_started: Arc<Semaphore>,
    planner_release: Arc<Semaphore>,
    block_titles: Arc<Mutex<HashSet<String>>>,
    blocked_tasks: Arc<Mutex<HashSet<String>>>,
    planner_calls: Arc<Mutex<HashMap<String, usize>>>,
    block_recovery_node: Arc<std::sync::atomic::AtomicBool>,
    node_started: Arc<Semaphore>,
    node_release: Arc<Semaphore>,
}

impl Default for Mock {
    fn default() -> Self {
        Self {
            requests: Arc::default(),
            planner_started: Arc::new(Semaphore::new(0)),
            planner_release: Arc::new(Semaphore::new(0)),
            block_titles: Arc::default(),
            blocked_tasks: Arc::default(),
            planner_calls: Arc::default(),
            block_recovery_node: Arc::default(),
            node_started: Arc::new(Semaphore::new(0)),
            node_release: Arc::new(Semaphore::new(0)),
        }
    }
}

impl Mock {
    fn block_first_planner_for(&self, title: &str) {
        self.block_titles.lock().unwrap().insert(title.to_owned());
    }
}

fn latest_user(body: &Value) -> String {
    body["messages"]
        .as_array()
        .and_then(|messages| {
            messages
                .iter()
                .rev()
                .find(|message| message["role"] == "user")
        })
        .and_then(|message| message["content"].as_str())
        .unwrap_or_default()
        .to_owned()
}

fn first_user(body: &Value) -> String {
    body["messages"]
        .as_array()
        .and_then(|messages| messages.iter().find(|message| message["role"] == "user"))
        .and_then(|message| message["content"].as_str())
        .unwrap_or_default()
        .to_owned()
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

fn node_reply(instructions: &str) -> String {
    if instructions.contains("recovery-node-invalid") {
        "invalid node JSON".to_owned()
    } else if instructions.contains("recovery-repaired") {
        json!({"summary":"recovery repaired evidence"}).to_string()
    } else if instructions.contains("recovery-original") {
        json!({"summary":"recovery original evidence"}).to_string()
    } else if instructions.contains("repair-quoted") {
        json!({"summary":"\"repair\" anchor *evidence* [kept]"}).to_string()
    } else if instructions.contains("parallel-a") {
        "parallel-a evidence".to_owned()
    } else if instructions.contains("parallel-b") {
        "parallel-b evidence".to_owned()
    } else if instructions.contains("router prompt example") {
        json!({
            "summary": "The router prompt example ran.",
            "evidence": ["prompt-example evidence"]
        })
        .to_string()
    } else if instructions.contains("analysis-anchor") {
        "The analysis found analysis-anchor evidence.".to_owned()
    } else {
        "The implementation produced implementation-anchor evidence.".to_owned()
    }
}

fn workflow_verification(request: &Value) -> String {
    let outputs = request["inputs"]["outputs"]
        .as_object()
        .expect("workflow verification outputs");
    let (node_id, quote) = outputs.iter().next().expect("workflow node output");
    let passed = !outputs.values().any(|value| {
        value
            .as_str()
            .is_some_and(|output| output.contains("recovery original evidence"))
    });
    let criteria = request["criteria"]
        .as_array()
        .expect("workflow criteria")
        .iter()
        .map(|criterion| {
            json!({
                "criterion": criterion,
                "passed": passed,
                "evidence": [{"nodeId": node_id, "quote": quote}]
            })
        })
        .collect::<Vec<_>>();
    json!({"passed": passed, "criteria": criteria, "summary": if passed {"Phase output was verified."} else {"The artifact is missing its required check; repair it."}})
        .to_string()
}

fn plan(request: &Value, planner_call: usize) -> String {
    let task = &request["task"];
    let phases = request["phases"].as_array().expect("phase history");
    let title = task["title"].as_str().unwrap_or_default();
    if title.starts_with("recover ") {
        if title == "recover reject failed proof" && planner_call == 2 {
            return json!({"decision":"complete","summary":"Unsupported failed phase claim.","criteriaEvidence":[{"criterion":task["criteria"][0],"phaseOrdinal":0,"nodeId":"work","quote":"recovery original evidence"}]}).to_string();
        }
        if phases.iter().any(|phase| phase["state"] == "completed") {
            let source = phases
                .iter()
                .find(|phase| phase["state"] == "completed")
                .unwrap();
            return json!({"decision":"complete","summary":"Recovered with verified repair evidence.","criteriaEvidence":[{"criterion":task["criteria"][0],"phaseOrdinal":source["ordinal"],"nodeId":"work","quote":"recovery repaired evidence"}]}).to_string();
        }
        let instruction = if phases.is_empty() || title == "recover always fail" {
            if title == "recover failed node" {
                "recovery-node-invalid"
            } else {
                "recovery-original"
            }
        } else {
            "recovery-repaired"
        };
        return json!({"decision":"continue","processId":"implementation","graph":{
            "schemaVersion":3,"objective":"Recover the requested artifact","criteria":["The artifact has check evidence."],"maxConcurrency":1,
            "nodes":[{"id":"work","capability":"agent","instructions":instruction,"dependsOn":[],"inputs":[],"outputs":[],"timeoutSeconds":60,"maxAttempts":1,
                "inputSchema":{"type":"object","properties":{},"additionalProperties":false},
                "outputSchema":{"type":"object","properties":{"summary":{"type":"string"}},"required":["summary"],"additionalProperties":false}}]
        }}).to_string();
    }
    if let Some(rest) = title.strip_prefix("repair planner ") {
        if !phases.is_empty() {
            return json!({"decision":"complete","summary":"Repaired plan ran.","criteriaEvidence":[{"criterion":task["criteria"][0],"phaseOrdinal":0,"nodeId":"work","quote":"anchor *evidence* [kept]"}]}).to_string();
        }
        let schema = if planner_call == 1 || rest == "stays invalid" {
            json!({"type":"object","properties":{},"additionalProperties":false,"arguments":{}})
        } else {
            json!({"type":"object","properties":{},"additionalProperties":false})
        };
        let reply = json!({"decision":"continue","processId":"analysis","graph":{
            "schemaVersion":3,"objective":"Produce repaired evidence","criteria":["Repaired evidence is produced."],"maxConcurrency":1,
            "nodes":[{"id":"work","capability":"agent","instructions":"repair-quoted evidence","dependsOn":[],"inputs":[],"outputs":[],"timeoutSeconds":60,"maxAttempts":1,
                "inputSchema":schema,
                "outputSchema":{"type":"object","properties":{"summary":{"type":"string"}},"required":["summary"],"additionalProperties":false},"arguments":{}}]
        }}).to_string();
        if planner_call == 1 && rest == "truncated json" {
            return reply[..reply.len() - 2].to_owned();
        }
        return reply;
    }
    if title == "different generated graph" {
        if phases.is_empty() {
            return json!({
                "decision": "continue", "processId": "general_response",
                "graph": {
                    "schemaVersion": 2, "objective": "Complete the short request",
                    "criteria": ["Both generated outputs are present."], "maxConcurrency": 2,
                    "nodes": [
                        {"id":"first", "capability":"agent", "instructions":"Produce parallel-a.",
                         "dependsOn":[], "inputs":[], "outputs":[], "timeoutSeconds":60, "maxAttempts":1},
                        {"id":"second", "capability":"agent", "instructions":"Produce parallel-b.",
                         "dependsOn":[], "inputs":[], "outputs":[], "timeoutSeconds":60, "maxAttempts":1}
                    ]
                }
            }).to_string();
        }
        return json!({
            "decision":"complete", "summary":"Both outputs were produced.",
            "criteriaEvidence":[{"criterion":task["criteria"][0], "phaseOrdinal":0,
                "nodeId":"first", "quote":"parallel-a evidence"}]
        })
        .to_string();
    }
    if title == "fabricated completion evidence" {
        if phases.is_empty() {
            return json!({
                "decision":"continue", "processId":"analysis",
                "graph": {
                    "schemaVersion":2, "objective":"Inspect the request",
                    "criteria":["A result is produced."], "maxConcurrency":1,
                    "nodes":[{"id":"analysis", "capability":"agent",
                        "instructions":"Produce analysis-anchor evidence.", "dependsOn":[],
                        "inputs":[], "outputs":[], "timeoutSeconds":60, "maxAttempts":1}]
                }
            })
            .to_string();
        }
        if planner_call >= 3 {
            return json!({
                "decision":"complete", "summary":"The result is supported by the analysis output.",
                "criteriaEvidence":[{"criterion":task["criteria"][0],"phaseOrdinal":0,
                    "nodeId":"analysis","quote":"analysis-anchor evidence"}]
            })
            .to_string();
        }
        return json!({
            "decision":"complete", "summary":"This claim is unsupported.",
            "criteriaEvidence":[{"criterion":task["criteria"][0], "phaseOrdinal":0,
                "nodeId":"analysis", "quote":"fabricated proof"}]
        })
        .to_string();
    }
    if phases.is_empty() {
        return json!({
            "decision": "continue",
            "processId": "analysis",
            "graph": {
                "schemaVersion": 2,
                "objective": "Analyze the Task request",
                "criteria": ["Analysis evidence is produced."],
                "maxConcurrency": 1,
                "nodes": [{
                    "id": "analysis",
                    "capability": "agent",
                    "instructions": "Produce analysis-anchor evidence.",
                    "dependsOn": [], "inputs": [], "outputs": [],
                    "timeoutSeconds": 60, "maxAttempts": 1
                }]
            }
        })
        .to_string();
    }
    if phases.len() == 1 {
        return json!({
            "decision": "continue",
            "processId": "implementation",
            "graph": {
                "schemaVersion": 2,
                "objective": "Implement the Task request",
                "criteria": ["Implementation evidence is produced."],
                "maxConcurrency": 1,
                "nodes": [{
                    "id": "implementation",
                    "capability": "agent",
                    "instructions": "Produce implementation-anchor evidence.",
                    "dependsOn": [], "inputs": [], "outputs": [],
                    "timeoutSeconds": 60, "maxAttempts": 1
                }]
            }
        })
        .to_string();
    }
    json!({
        "decision": "complete",
        "summary": "The requested analysis and implementation evidence was produced.",
        "criteriaEvidence": [
            {"criterion": task["criteria"][0], "phaseOrdinal": 0,
             "nodeId": "analysis", "quote": "analysis-anchor evidence"},
            {"criterion": task["criteria"][1], "phaseOrdinal": 1,
             "nodeId": "implementation", "quote": "implementation-anchor evidence"}
        ]
    })
    .to_string()
}

fn router_prompt_example(system: &str, request: &Value) -> Value {
    let router_prompt = system
        .split_once("TASK_PROCESS_ROUTER")
        .expect("router prompt")
        .1;
    let mut example = router_prompt
        .char_indices()
        .filter_map(|(offset, character)| (character == '{').then_some(offset))
        .filter_map(|offset| {
            let mut deserializer = serde_json::Deserializer::from_str(&router_prompt[offset..]);
            Value::deserialize(&mut deserializer).ok()
        })
        .find(|value| value["decision"] == "continue" && value["graph"].is_object())
        .expect("router prompt continuation example must be JSON");

    let process_id = request["preferredProcess"]["id"]
        .as_str()
        .or_else(|| {
            request["processes"]
                .as_array()?
                .iter()
                .find(|process| process["enabled"] == true)?["id"]
                .as_str()
        })
        .expect("an enabled process in the real router request")
        .to_owned();
    example["processId"] = json!(process_id);

    let agent_ids = request["agents"]
        .as_array()
        .expect("router agent catalog")
        .iter()
        .filter_map(|agent| agent["id"].as_str())
        .collect::<Vec<_>>();
    let agents = agent_ids.iter().copied().collect::<HashSet<_>>();
    let fallback_agent = agent_ids
        .first()
        .copied()
        .expect("a registered agent in the real router request");
    for node in example["graph"]["nodes"]
        .as_array_mut()
        .expect("prompt graph nodes")
    {
        if node["capability"] == "agent_session"
            && !node["agentId"]
                .as_str()
                .is_some_and(|agent| agents.contains(agent))
        {
            node["agentId"] = json!(fallback_agent);
        }
    }
    example
}

fn prompt_example_completion(request: &Value, system: &str) -> String {
    let example = router_prompt_example(system, request);
    json!({
        "decision": "complete",
        "summary": "The router prompt example completed its phase.",
        "criteriaEvidence": [{
            "criterion": request["task"]["criteria"][0],
            "phaseOrdinal": 0,
            "nodeId": example["graph"]["nodes"][0]["id"],
            "quote": "prompt-example evidence"
        }]
    })
    .to_string()
}

async fn completions(State(mock): State<Mock>, Json(body): Json<Value>) -> String {
    mock.requests.lock().unwrap().push(body.clone());
    let user = latest_user(&body);
    let value = serde_json::from_str::<Value>(&user).ok();
    let system = body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|message| matches!(message["role"].as_str(), Some("system" | "developer")))
        .filter_map(|message| message["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n");

    if system.contains("TASK_PROCESS_ROUTER") {
        let value = serde_json::from_str::<Value>(&first_user(&body)).ok();
        let title = value
            .as_ref()
            .and_then(|value| value["task"]["title"].as_str())
            .unwrap_or_default()
            .to_owned();
        let planner_call = {
            let mut planner_calls = mock.planner_calls.lock().unwrap();
            let call = planner_calls.entry(title.clone()).or_default();
            *call += 1;
            *call
        };
        let should_block = mock.block_titles.lock().unwrap().contains(&title);
        let first_for_task =
            should_block && mock.blocked_tasks.lock().unwrap().insert(title.clone());
        if first_for_task {
            mock.planner_started.add_permits(1);
            mock.planner_release
                .acquire()
                .await
                .expect("planner release semaphore")
                .forget();
        }
        if title == "router prompt example" {
            let request = value.as_ref().expect("planner JSON");
            if planner_call == 1 {
                return sse(&router_prompt_example(&system, request).to_string());
            }
            return sse(&prompt_example_completion(request, &system));
        }
        return sse(&plan(value.as_ref().expect("planner JSON"), planner_call));
    }
    let request = value.expect("workflow node JSON");
    let instructions = request["instructions"].as_str().unwrap_or_default();
    if instructions.starts_with("Evaluate every success criterion") {
        sse(&workflow_verification(&request))
    } else {
        if instructions.starts_with("recovery-original")
            && mock
                .block_recovery_node
                .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            mock.node_started.add_permits(1);
            mock.node_release.acquire().await.unwrap().forget();
        }
        sse(&node_reply(instructions))
    }
}

struct Harness {
    api: Signed,
    state: Option<rushdino_server::AppState>,
    mock: Mock,
    app_server: OwnedServer,
    llm_server: OwnedServer,
}

impl Harness {
    async fn start(home: &Path) -> Self {
        init::ensure_rushdino_dir_at(home).expect("initialize temporary runtime home");
        let mock = Mock::default();
        let llm_server = OwnedServer::start(
            Router::new()
                .route("/v1/chat/completions", post(completions))
                .with_state(mock.clone()),
        )
        .await;
        let (api, state, app_server) = start_app(home, &llm_server.base).await;
        Self {
            api,
            state: Some(state),
            mock,
            app_server,
            llm_server,
        }
    }
}

async fn start_app(
    home: &Path,
    llm_base: &str,
) -> (Signed, rushdino_server::AppState, OwnedServer) {
    let (config, credentials) = fixture_config(home, llm_base);
    let (app, state) = crate::support::build_test_app_with_state(home, config, credentials).await;
    let app_server = OwnedServer::start(app).await;
    let api = Signed::new(app_server.base.clone(), SECRET);
    (api, state, app_server)
}

fn fixture_config(home: &Path, llm_base: &str) -> (AppConfig, CredentialsConfig) {
    let mut config =
        AppConfig::load_from_path(&home.join("config.toml")).expect("load temporary config");
    config.profiles = vec![ProviderProfile {
        id: "task-process-mock".to_owned(),
        name: "task-process-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        default_model: "gpt-6-astra".to_owned(),
        base_url: Some(format!("{llm_base}/v1")),
    }];
    config.security.hmac_auth_enabled = true;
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

async fn wait_for_state(api: &Signed, task_id: &str, target: &str) -> Value {
    let result = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let task = api.get(&format!("/api/tasks/{task_id}")).await;
            if task["state"] == target {
                return task;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    match result {
        Ok(task) => task,
        Err(_) => panic!(
            "Task {task_id} did not reach {target}: {}",
            api.get(&format!("/api/tasks/{task_id}")).await
        ),
    }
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
async fn failed_phases_plan_repairs_without_replaying_attempts_or_accepting_failed_proof() {
    let home = tempfile::tempdir().unwrap();
    let mut harness = Harness::start(home.path()).await;
    let mut evidence = Evidence::new(
        "task_phase_recovery",
        "task_processes::failed_phases_plan_repairs_without_replaying_attempts_or_accepting_failed_proof",
    );
    let workspace = home.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let project = harness
        .api
        .post(
            "/api/projects",
            json!({"name":"Recovery Project","path":workspace.to_string_lossy()}),
        )
        .await;
    for title in [
        "recover failed verifier",
        "recover failed node",
        "recover reject failed proof",
    ] {
        let created = harness.api.post("/api/tasks", json!({"commandId":title,"expectedVersion":0,"title":title,"request":"Repair the artifact and verify its checks.","criteria":["The artifact has check evidence."],"projectId":project["id"],"preferredProcessId":"implementation"})).await;
        let id = created["id"].as_str().unwrap();
        harness
            .api
            .post(
                &format!("/api/tasks/{id}/commands"),
                json!({"commandId":"start","expectedVersion":0,"action":"start"}),
            )
            .await;
        let mut task = wait_for_task_settlement(&harness.api, id).await;
        if title == "recover reject failed proof" {
            assert_eq!(
                task["state"], "needs_attention",
                "failed phase output must not support Task completion: {task}"
            );
            assert!(
                task["reason"].as_str().unwrap().contains("source evidence"),
                "the completion decision must reach evidence validation: {task}"
            );
            assert!(task["result"].is_null());
            evidence.record("failed_phase_cannot_complete_task", task.clone());
            harness.api.post(&format!("/api/tasks/{id}/commands"), json!({"commandId":"resume","expectedVersion":task["version"],"action":"resume"})).await;
            task = wait_for_task_settlement(&harness.api, id).await;
        }
        assert_eq!(
            task["state"], "completed",
            "a settled failure must plan a repair: {task}"
        );
        let phases = task["phases"].as_array().unwrap();
        let failed = &phases[0];
        let original = harness
            .api
            .get(&format!(
                "/api/workflows/{}",
                failed["workflowId"].as_str().unwrap()
            ))
            .await;
        assert_eq!(original["state"], "failed");
        let node_attempts: Vec<_> = original["attempts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|attempt| attempt["nodeId"] == "work")
            .collect();
        assert_eq!(
            node_attempts.len(),
            1,
            "repair must create a new graph instead of replaying an exhausted attempt"
        );
        assert_ne!(phases.last().unwrap()["workflowId"], failed["workflowId"]);
        let router_requests: Vec<Value> = harness
            .mock
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter_map(|body| serde_json::from_str(&latest_user(body)).ok())
            .filter(|request: &Value| request["task"]["id"] == id)
            .collect();
        let outcome = &router_requests[1]["phases"][0];
        assert_eq!(outcome["state"], "failed");
        assert_eq!(outcome["workflowId"], original["workflowId"]);
        assert!(
            !outcome["attempts"].as_array().unwrap().is_empty(),
            "planner must receive the actual failed attempts"
        );
        if title != "recover failed node" {
            assert!(
                outcome["attempts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|attempt| attempt["nodeId"] == "__verify"
                        && attempt["output"]
                            .as_str()
                            .is_some_and(|output| output.contains("missing its required check"))),
                "planner must receive the failed verifier report: {outcome}"
            );
        }
        let (status, refusal) = harness.api.call(reqwest::Method::POST, &format!("/api/workflows/{}/commands", original["workflowId"].as_str().unwrap()), Some(json!({"action":"retry","commandId":"retry-retired-phase","expectedVersion":original["workflowVersion"]}))).await;
        assert_eq!(
            status,
            reqwest::StatusCode::CONFLICT,
            "a consumed phase must stay immutable"
        );
        assert_eq!(refusal["error"], "task_phase_outcome_frozen", "{refusal}");
        assert!(!original["availableActions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|action| matches!(action.as_str(), Some("retry" | "resume" | "start"))));
        evidence.record(
            title,
            json!({"task":task,"failedExecution":original,"plannerFailureEvidence":outcome}),
        );
    }
    let bounded = harness.api.post("/api/tasks", json!({"commandId":"bounded-failure","expectedVersion":0,"title":"recover always fail","request":"Repair the artifact within the Task limits.","criteria":["The artifact has check evidence."],"projectId":project["id"],"preferredProcessId":"implementation"})).await;
    let bounded_id = bounded["id"].as_str().unwrap();
    harness
        .api
        .post(
            &format!("/api/tasks/{bounded_id}/commands"),
            json!({"commandId":"start","expectedVersion":0,"action":"start"}),
        )
        .await;
    let bounded = wait_for_task_settlement(&harness.api, bounded_id).await;
    assert_eq!(bounded["state"], "needs_attention");
    assert_eq!(
        bounded["phaseCount"], 8,
        "recovery must retain the Task phase bound"
    );
    assert!(
        bounded["reason"].as_str().unwrap().contains("phase limit"),
        "{bounded}"
    );
    let (status, _) = harness.api.call(reqwest::Method::POST, &format!("/api/tasks/{bounded_id}/commands"), Some(json!({"commandId":"resume","expectedVersion":bounded["version"],"action":"resume"}))).await;
    assert_eq!(status, reqwest::StatusCode::CONFLICT);
    evidence.record("repair_is_bounded", bounded);
    evidence
        .snapshot(harness.state.as_ref().unwrap().pool().as_ref())
        .await;
    harness.app_server.stop().await;
    harness.llm_server.stop().await;
}

#[tokio::test]
async fn task_routes_by_phase_outcome_pins_process_snapshots_and_cancels_planning() {
    let home = tempfile::tempdir().expect("temporary runtime home");
    let mut harness = Harness::start(home.path()).await;
    let mut evidence = Evidence::new(
        "task_processes",
        "task_processes::task_routes_by_phase_outcome_pins_process_snapshots_and_cancels_planning",
    );

    let processes = harness.api.get("/api/processes").await["items"]
        .as_array()
        .expect("process catalog")
        .clone();
    assert!(processes.iter().any(|process| process["id"] == "analysis"));
    let analysis = harness
        .api
        .send(
            reqwest::Method::PUT,
            "/api/processes/analysis",
            json!({
                "expectedVersion": 1,
                "name": "Analysis",
                "purpose": "Inspect the incoming request",
                "instructions": "Use the analysis guide revision 1.",
                "completionCriteria": ["Analysis evidence is produced."],
                "enabled": true,
                "maxNodes": 2
            }),
        )
        .await;
    assert_eq!(analysis["version"], 2);
    let (stale_status, stale_body) = harness
        .api
        .call(
            reqwest::Method::PUT,
            "/api/processes/analysis",
            Some(json!({
                "expectedVersion": 1,
                "name": "Stale Analysis",
                "purpose": "Stale write",
                "instructions": "Must be rejected.",
                "completionCriteria": ["Stale."],
                "enabled": true,
                "maxNodes": 1
            })),
        )
        .await;
    assert_eq!(stale_status, reqwest::StatusCode::CONFLICT, "{stale_body}");

    let workspace = home.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("create Project workspace");
    let project = harness
        .api
        .post(
            "/api/projects",
            json!({
                "name": "Task Process Project", "path": workspace.to_string_lossy()
            }),
        )
        .await;
    let project_id = project["id"].as_str().expect("Project ID").to_owned();
    let created = harness.api.post("/api/tasks", json!({
        "commandId": "task-dynamic-create",
        "expectedVersion": 0,
        "title": "dynamic outcome routing",
        "request": "Produce analysis and implementation evidence.",
        "criteria": ["Analysis result is supported.", "Implementation result is supported."],
        "projectId": project_id.clone(),
        "preferredProcessId": "analysis"
    })).await;
    let task_id = created["id"].as_str().expect("Task ID").to_owned();
    let updated = harness.api.send(reqwest::Method::PUT, &format!("/api/tasks/{task_id}"), json!({
        "commandId": "task-dynamic-update",
        "expectedVersion": 0,
        "title": "dynamic outcome routing",
        "request": "Produce analysis and implementation evidence.",
        "criteria": ["Analysis result is supported.", "Implementation result is supported."],
        "projectId": project_id.clone(),
        "preferredProcessId": "analysis"
    })).await;
    assert_eq!(updated["version"], 1);
    assert!(
        updated["startedAt"].is_null(),
        "draft has not started: {updated}"
    );
    harness
        .mock
        .block_first_planner_for("dynamic outcome routing");
    let started = harness
        .api
        .post(
            &format!("/api/tasks/{task_id}/commands"),
            json!({
                "commandId": "task-dynamic-start",
                "expectedVersion": 1,
                "action": "start"
            }),
        )
        .await;
    assert_eq!(started["state"], "planning");

    tokio::time::timeout(
        Duration::from_secs(15),
        harness.mock.planner_started.acquire(),
    )
    .await
    .expect("planner barrier timed out")
    .expect("first plan reached provider")
    .forget();
    let detail_while_planning = harness.api.get(&format!("/api/tasks/{task_id}")).await;
    assert_eq!(detail_while_planning["phases"][0]["process"]["version"], 2);
    assert_eq!(
        detail_while_planning["startedAt"], detail_while_planning["phases"][0]["createdAt"],
        "startedAt is the first phase start: {detail_while_planning}"
    );
    let revised_analysis = harness
        .api
        .send(
            reqwest::Method::PUT,
            "/api/processes/analysis",
            json!({
                "expectedVersion": 2,
                "name": "Analysis",
                "purpose": "Inspect the incoming request",
                "instructions": "Use the analysis guide revision 2.",
                "completionCriteria": ["Analysis evidence is produced."],
                "enabled": true,
                "maxNodes": 2
            }),
        )
        .await;
    assert_eq!(revised_analysis["version"], 3);
    harness.mock.planner_release.add_permits(1);

    let completed = wait_for_state(&harness.api, &task_id, "completed").await;
    assert_eq!(completed["phaseCount"], 2);
    assert_eq!(completed["phases"][0]["process"]["version"], 2);
    assert_eq!(completed["startedAt"], detail_while_planning["startedAt"]);
    let listed = harness
        .api
        .get(&format!("/api/tasks?projectId={project_id}"))
        .await;
    assert!(listed["items"]
        .as_array()
        .expect("task list")
        .iter()
        .any(|task| task["id"] == task_id.as_str() && task["startedAt"] == completed["startedAt"]));
    assert_eq!(completed["phases"][1]["process"]["id"], "implementation");
    assert!(completed["result"]
        .as_str()
        .is_some_and(|result| result.contains("analysis and implementation")));
    let planner_inputs = harness
        .mock
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter_map(|request| {
            let content = latest_user(request);
            serde_json::from_str::<Value>(&content).ok().filter(|_| {
                request["messages"]
                    .to_string()
                    .contains("TASK_PROCESS_ROUTER")
            })
        })
        .collect::<Vec<_>>();
    assert!(
        planner_inputs.len() >= 3,
        "expected one decision per phase and one completion check"
    );
    assert!(planner_inputs[1]["phases"]
        .to_string()
        .contains("analysis-anchor evidence"));
    let phase_workflows = completed["phases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|phase| {
            phase["workflowId"]
                .as_str()
                .expect("child Workflow ID")
                .to_owned()
        })
        .collect::<Vec<_>>();
    let mut children = Vec::new();
    for id in &phase_workflows {
        children.push(harness.api.get(&format!("/api/workflows/{id}")).await);
    }
    assert!(children
        .iter()
        .all(|workflow| workflow["state"] == "completed"));
    evidence.record(
        "dynamic_routing",
        json!({
            "task": completed,
            "analysisProcessAfterRevision": revised_analysis,
            "plannerSawPhaseOutcome": planner_inputs[1]["phases"][0],
            "verifiedChildren": children,
        }),
    );

    let parallel = harness
        .api
        .post(
            "/api/tasks",
            json!({
                "commandId":"task-parallel-create", "expectedVersion":0,
                "title":"different generated graph", "request":"Produce two independent results.",
                "criteria":["Both results are present."], "projectId":project_id.clone(),
                "preferredProcessId":"general_response"
            }),
        )
        .await;
    let parallel_id = parallel["id"].as_str().expect("parallel Task ID");
    harness
        .api
        .post(
            &format!("/api/tasks/{parallel_id}/commands"),
            json!({
                "commandId":"task-parallel-start", "expectedVersion":0, "action":"start"
            }),
        )
        .await;
    let parallel_completed = wait_for_state(&harness.api, parallel_id, "completed").await;
    assert_eq!(parallel_completed["phaseCount"], 1);
    assert_eq!(
        parallel_completed["phases"][0]["process"]["id"],
        "general_response"
    );
    let parallel_child = harness
        .api
        .get(&format!(
            "/api/workflows/{}",
            parallel_completed["phases"][0]["workflowId"]
                .as_str()
                .unwrap()
        ))
        .await;
    assert_eq!(
        parallel_child["graph"]["nodes"].as_array().unwrap().len(),
        2
    );
    evidence.record(
        "different_graph_shape",
        json!({
            "task":parallel_completed, "child":parallel_child
        }),
    );

    let fabricated = harness
        .api
        .post(
            "/api/tasks",
            json!({
                "commandId":"task-fabricated-create", "expectedVersion":0,
                "title":"fabricated completion evidence", "request":"Complete with evidence.",
                "criteria":["The result is supported."], "projectId":project_id.clone(),
                "preferredProcessId":"analysis"
            }),
        )
        .await;
    let fabricated_id = fabricated["id"].as_str().expect("fabricated Task ID");
    harness
        .api
        .post(
            &format!("/api/tasks/{fabricated_id}/commands"),
            json!({
                "commandId":"task-fabricated-start", "expectedVersion":0, "action":"start"
            }),
        )
        .await;
    let needs_attention = wait_for_state(&harness.api, fabricated_id, "needs_attention").await;
    assert!(needs_attention["result"].is_null());
    assert!(needs_attention["reason"]
        .as_str()
        .is_some_and(|reason| !reason.trim().is_empty()));
    evidence.record("fabricated_completion_rejected", needs_attention.clone());
    let live_general = harness.api.send(reqwest::Method::PUT, "/api/processes/general_response", json!({
        "expectedVersion":1,"name":"General response","purpose":"Updated live catalog",
        "instructions":"Use the new live guide.","completionCriteria":["Supported answer."],"enabled":true,"maxNodes":4
    })).await;
    assert_eq!(live_general["version"], 2);

    let recovered = harness
        .api
        .post(
            &format!("/api/tasks/{fabricated_id}/commands"),
            json!({
                "commandId":"task-fabricated-resume",
                "expectedVersion":needs_attention["version"],
                "action":"resume"
            }),
        )
        .await;
    assert_eq!(recovered["state"], "planning");
    let recovered = wait_for_state(&harness.api, fabricated_id, "completed").await;
    let recovered_planner_calls: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM task_planner_calls WHERE task_id=?")
            .bind(fabricated_id)
            .fetch_one(harness.state.as_ref().unwrap().pool().as_ref())
            .await
            .expect("planner retry count");
    assert_eq!(
        recovered_planner_calls, 3,
        "resume should issue a new planning request instead of replaying fabricated evidence"
    );
    let retry_request = harness
        .mock
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter_map(|body| serde_json::from_str::<Value>(&latest_user(body)).ok())
        .rfind(|request| request["task"]["title"] == "fabricated completion evidence")
        .expect("retry provider request");
    let retried_general = retry_request["processes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|process| process["id"] == "general_response")
        .unwrap();
    assert_eq!(
        retried_general["version"], 1,
        "resume must retain the rejected outcome's catalog despite the live update"
    );
    evidence.record("fabricated_evidence_retry_completed", recovered);

    let cancellation = harness
        .api
        .post(
            "/api/tasks",
            json!({
                "commandId": "task-cancel-create", "expectedVersion": 0,
                "title": "cancel during planning", "request": "Do not create a child Workflow.",
                "criteria": ["No child starts."], "projectId": project_id.clone(),
                "preferredProcessId": "analysis"
            }),
        )
        .await;
    let cancellation_id = cancellation["id"].as_str().expect("cancellation Task ID");
    harness
        .mock
        .block_first_planner_for("cancel during planning");
    harness
        .api
        .post(
            &format!("/api/tasks/{cancellation_id}/commands"),
            json!({
                "commandId": "task-cancel-start", "expectedVersion": 0, "action": "start"
            }),
        )
        .await;
    tokio::time::timeout(
        Duration::from_secs(15),
        harness.mock.planner_started.acquire(),
    )
    .await
    .expect("planner barrier timed out")
    .expect("cancellation planner reached provider")
    .forget();
    let cancelling = harness
        .api
        .post(
            &format!("/api/tasks/{cancellation_id}/commands"),
            json!({
                "commandId": "task-cancel-command", "expectedVersion": 1, "action": "cancel"
            }),
        )
        .await;
    assert!(["cancelling", "cancelled"].contains(&cancelling["state"].as_str().unwrap_or_default()));
    harness.mock.planner_release.add_permits(1);
    let cancelled = wait_for_state(&harness.api, cancellation_id, "cancelled").await;
    assert!(cancelled["phases"]
        .as_array()
        .unwrap()
        .iter()
        .all(|phase| phase["workflowId"].is_null()));
    evidence.record("cancel_during_planning", cancelled);

    let disabled_analysis = harness
        .api
        .send(
            reqwest::Method::PUT,
            "/api/processes/analysis",
            json!({
                "expectedVersion":3,
                "name":"Analysis",
                "purpose":"Disabled after the Task snapshot was admitted.",
                "instructions":"This revision is disabled.",
                "completionCriteria":["Analysis evidence is produced."],
                "enabled":false,
                "maxNodes":2
            }),
        )
        .await;
    assert_eq!(disabled_analysis["version"], 4);
    let replayed_create = harness
        .api
        .post(
            "/api/tasks",
            json!({
                "commandId":"task-dynamic-create",
                "expectedVersion":0,
                "title":"dynamic outcome routing",
                "request":"Produce analysis and implementation evidence.",
                "criteria":["Analysis result is supported.", "Implementation result is supported."],
                "projectId":project_id.clone(),
                "preferredProcessId":"analysis"
            }),
        )
        .await;
    assert_eq!(replayed_create["id"], task_id);
    assert_eq!(replayed_create["replayed"], true);
    let replayed_update = harness
        .api
        .send(
            reqwest::Method::PUT,
            &format!("/api/tasks/{task_id}"),
            json!({
                "commandId":"task-dynamic-update",
                "expectedVersion":0,
                "title":"dynamic outcome routing",
                "request":"Produce analysis and implementation evidence.",
                "criteria":["Analysis result is supported.", "Implementation result is supported."],
                "projectId":project_id.clone(),
                "preferredProcessId":"analysis"
            }),
        )
        .await;
    assert_eq!(replayed_update["id"], task_id);
    assert_eq!(replayed_update["replayed"], true);

    evidence
        .snapshot(harness.state.as_ref().unwrap().pool().as_ref())
        .await;
    harness.app_server.stop().await;
}

#[tokio::test]
async fn malformed_planner_replies_get_one_repair_turn_with_diagnostics() {
    let home = tempfile::tempdir().unwrap();
    let mut harness = Harness::start(home.path()).await;
    let mut evidence = Evidence::new(
        "task_planner_repair",
        "task_processes::malformed_planner_replies_get_one_repair_turn_with_diagnostics",
    );
    let workspace = home.path().join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let project = harness
        .api
        .post(
            "/api/projects",
            json!({"name":"Planner Repair Project","path":workspace.to_string_lossy()}),
        )
        .await;
    for (title, feedback) in [
        ("repair planner invalid graph", "schema_keyword_unsupported"),
        ("repair planner truncated json", "not a valid decision"),
        ("repair planner stays invalid", "schema_keyword_unsupported"),
    ] {
        let created = harness.api.post("/api/tasks", json!({"commandId":title,"expectedVersion":0,"title":title,"request":"Produce repaired evidence.","criteria":["Repaired evidence is produced."],"projectId":project["id"]})).await;
        let id = created["id"].as_str().unwrap();
        harness
            .api
            .post(
                &format!("/api/tasks/{id}/commands"),
                json!({"commandId":"start","expectedVersion":0,"action":"start"}),
            )
            .await;
        let task = wait_for_task_settlement(&harness.api, id).await;
        let router_requests: Vec<Value> = harness
            .mock
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|body| first_user(body).contains(id))
            .cloned()
            .collect();
        let repair = router_requests
            .iter()
            .find(|body| latest_user(body) != first_user(body))
            .unwrap_or_else(|| panic!("{title}: planner received no repair turn"));
        assert!(
            latest_user(repair).contains(feedback),
            "{title}: repair turn must carry the rejection diagnostics: {}",
            latest_user(repair)
        );
        assert_eq!(
            repair["messages"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|message| message["role"] == "assistant")
                .count(),
            1,
            "{title}: repair turn must include the rejected reply"
        );
        if title == "repair planner stays invalid" {
            assert_eq!(task["state"], "needs_attention", "{task}");
            assert!(
                task["reason"]
                    .as_str()
                    .unwrap()
                    .contains("schema_keyword_unsupported at graph.nodes[0].inputSchema.arguments"),
                "a rejected graph must name its diagnostics: {task}"
            );
            assert_eq!(
                router_requests.len(),
                2,
                "only one repair turn is allowed per planning call"
            );
            let reason: String = sqlx::query_scalar(
                "SELECT reason FROM task_planner_calls WHERE task_id=? ORDER BY created_at DESC LIMIT 1",
            )
            .bind(task["id"].as_str().unwrap())
            .fetch_one(harness.state.as_ref().unwrap().pool().as_ref())
            .await
            .unwrap();
            assert!(
                reason.starts_with("Repaired a rejected reply.")
                    && reason.ends_with("Phase decision could not be accepted."),
                "the planner call must keep its repair diagnostics: {reason}"
            );
        } else {
            assert_eq!(task["state"], "completed", "{title}: {task}");
            let child = harness
                .api
                .get(&format!(
                    "/api/workflows/{}",
                    task["phases"][0]["workflowId"].as_str().unwrap()
                ))
                .await;
            assert!(
                child["attempts"].as_array().unwrap().iter().any(|attempt| {
                    attempt["nodeId"] == "work"
                        && attempt["status"] == "succeeded"
                        && attempt["output"].as_str().is_some_and(|output| {
                            serde_json::from_str::<Value>(output).unwrap()["summary"]
                                == "\"repair\" anchor *evidence* [kept]"
                        })
                }),
                "JSON node output must keep escapes and Markdown characters: {child}"
            );
        }
        evidence.record(title, task);
    }
    evidence
        .snapshot(harness.state.as_ref().unwrap().pool().as_ref())
        .await;
    harness.app_server.stop().await;
    harness.llm_server.stop().await;
}

#[tokio::test]
async fn task_router_prompt_example_starts_and_completes_a_child_workflow() {
    let home = tempfile::tempdir().expect("temporary runtime home");
    let mut harness = Harness::start(home.path()).await;
    let mut evidence = Evidence::new(
        "task_router_prompt_example",
        "task_processes::task_router_prompt_example_starts_and_completes_a_child_workflow",
    );

    let workspace = home.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("create Project workspace");
    let project = harness
        .api
        .post(
            "/api/projects",
            json!({
                "name": "Router Prompt Example Project",
                "path": workspace.to_string_lossy()
            }),
        )
        .await;
    let task = harness
        .api
        .post(
            "/api/tasks",
            json!({
                "commandId": "router-prompt-example-create",
                "expectedVersion": 0,
                "title": "router prompt example",
                "request": "Run the router prompt example graph and return prompt-example evidence.",
                "criteria": ["The prompt example graph completed."],
                "projectId": project["id"],
                "preferredProcessId": "analysis"
            }),
        )
        .await;
    let task_id = task["id"].as_str().expect("Task ID").to_owned();
    let agents = harness.api.get("/api/agents").await;
    let paused_agent = agents["items"]
        .as_array()
        .filter(|items| items.len() > 1)
        .and_then(|items| items.last()?["id"].as_str())
        .expect("at least two registered agents")
        .to_owned();
    sqlx::query("INSERT INTO auto_pause(item_kind,item_id,consecutive_failures,failing_run_ids,paused_reason,paused_at,updated_at) VALUES('agent',?,3,'[]','auto_paused_failures',?,?)")
        .bind(&paused_agent)
        .bind(chrono::Utc::now().to_rfc3339())
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(harness.state.as_ref().unwrap().pool().as_ref())
        .await
        .unwrap();
    let started = harness
        .api
        .post(
            &format!("/api/tasks/{task_id}/commands"),
            json!({
                "commandId": "router-prompt-example-start",
                "expectedVersion": 0,
                "action": "start"
            }),
        )
        .await;
    assert_eq!(started["state"], "planning");

    let completed = wait_for_task_settlement(&harness.api, &task_id).await;
    assert_eq!(
        completed["state"], "completed",
        "the graph shown in the live router prompt should pass normal admission and run: {completed}"
    );
    assert_eq!(completed["phaseCount"], 1);
    let child_id = completed["phases"][0]["workflowId"]
        .as_str()
        .expect("completed Task child Workflow ID");
    let child = harness.api.get(&format!("/api/workflows/{child_id}")).await;
    assert_eq!(child["state"], "completed", "{child}");
    assert_eq!(child["graph"]["schemaVersion"], 3);
    assert_eq!(child["graph"]["nodes"].as_array().unwrap().len(), 1);
    assert!(child["attempts"].as_array().is_some_and(|attempts| {
        attempts.iter().any(|attempt| {
            attempt["status"] == "succeeded"
                && attempt["output"]
                    .as_str()
                    .is_some_and(|output| output.contains("prompt-example evidence"))
        })
    }));

    let router_request = harness
        .mock
        .requests
        .lock()
        .unwrap()
        .iter()
        .find(|request| {
            request["messages"]
                .to_string()
                .contains("TASK_PROCESS_ROUTER")
                && latest_user(request).contains("router prompt example")
        })
        .cloned()
        .expect("Task sent the real router prompt to the provider");
    let system = router_request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| matches!(message["role"].as_str(), Some("system" | "developer")))
        .filter_map(|message| message["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let router_input: Value = serde_json::from_str(&latest_user(&router_request)).unwrap();
    assert!(
        !router_input["agents"]
            .as_array()
            .unwrap()
            .iter()
            .any(|agent| agent["id"] == paused_agent.as_str()),
        "the planner must not be offered an auto-paused agent: {}",
        router_input["agents"]
    );
    let prompt_example = router_prompt_example(&system, &router_input);
    assert_eq!(
        child["graph"]["nodes"][0]["capability"],
        prompt_example["graph"]["nodes"][0]["capability"]
    );
    assert_eq!(
        child["graph"]["nodes"][0]["inputSchema"],
        prompt_example["graph"]["nodes"][0]["inputSchema"]
    );
    assert_eq!(
        child["graph"]["nodes"][0]["outputSchema"],
        prompt_example["graph"]["nodes"][0]["outputSchema"]
    );
    let planner_span = planner_llm_span(harness.state.as_ref().unwrap(), &task_id).await;
    assert_eq!(planner_span["projectId"], project["id"], "{planner_span}");
    assert!(
        planner_span["promptTokens"].as_i64() > Some(0)
            && planner_span["completionTokens"].as_i64() > Some(0),
        "{planner_span}"
    );
    evidence.record(
        "router_prompt_example_child",
        json!({"task":completed,"child":child,"plannerSpan":planner_span}),
    );
    evidence
        .snapshot(harness.state.as_ref().unwrap().pool().as_ref())
        .await;
    harness.app_server.stop().await;
    harness.llm_server.stop().await;
}

#[tokio::test]
async fn restart_recovers_planning_and_requires_reconciliation_before_repair() {
    use crate::support::server::{open_db, start_server_with_env};
    let home = tempfile::tempdir().expect("temporary runtime home");
    init::ensure_rushdino_dir_at(home.path()).unwrap();
    let mock = Mock::default();
    let mut llm = OwnedServer::start(
        Router::new()
            .route(
                "/assets/*path",
                axum::routing::get(
                    |axum::extract::Path(path): axum::extract::Path<String>| async move {
                        if Path::new(&path)
                            .components()
                            .any(|part| !matches!(part, std::path::Component::Normal(_)))
                        {
                            return Err(axum::http::StatusCode::BAD_REQUEST);
                        }
                        tokio::fs::read(
                            Path::new(env!("CARGO_MANIFEST_DIR"))
                                .join("../common/src")
                                .join(path),
                        )
                        .await
                        .map_err(|_| axum::http::StatusCode::NOT_FOUND)
                    },
                ),
            )
            .route("/v1/chat/completions", post(completions))
            .with_state(mock.clone()),
    )
    .await;
    let (mut config, credentials) = fixture_config(home.path(), &llm.base);
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    config.host = "127.0.0.1".into();
    config.port = port;
    config
        .save_to_path(&home.path().join("config.toml"))
        .unwrap();
    credentials
        .save_to_path(&home.path().join("credentials.toml"))
        .unwrap();
    let asset_base = format!("{}/assets", llm.base);
    let mut server = start_server_with_env(
        home.path(),
        port,
        SECRET,
        &[("RUSHDINO_ASSETS_BASE", &asset_base)],
    )
    .await;
    let mut evidence = Evidence::new(
        "task_processes_restart",
        "task_processes::restart_recovers_planning_and_requires_reconciliation_before_repair",
    );
    let workspace = home.path().join("restart-workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let project = server
        .api
        .post(
            "/api/projects",
            json!({"name":"Restart Project","path":workspace.to_string_lossy()}),
        )
        .await;
    let task = server.api.post("/api/tasks",json!({"commandId":"restart-task-create","expectedVersion":0,"title":"restart recovery","request":"Recover the unfinished planning decision safely.","criteria":["The planned result is supported."],"projectId":project["id"],"preferredProcessId":"analysis"})).await;
    let task_id = task["id"].as_str().unwrap().to_owned();
    mock.block_first_planner_for("restart recovery");
    server
        .api
        .post(
            &format!("/api/tasks/{task_id}/commands"),
            json!({"commandId":"restart-task-start","expectedVersion":0,"action":"start"}),
        )
        .await;
    tokio::time::timeout(Duration::from_secs(15), mock.planner_started.acquire())
        .await
        .expect("planner barrier timed out")
        .unwrap()
        .forget();
    let planner_requests = mock.requests.lock().unwrap().len();
    let pending = server.api.get(&format!("/api/tasks/{task_id}")).await;
    assert_eq!(pending["state"], "planning");
    server.kill().await;
    server = start_server_with_env(
        home.path(),
        port,
        SECRET,
        &[("RUSHDINO_ASSETS_BASE", &asset_base)],
    )
    .await;
    let recovered = wait_for_state(&server.api, &task_id, "needs_attention").await;
    assert_eq!(recovered["phaseCount"], 1);
    assert!(recovered["phases"][0]["workflowId"].is_null());
    let pool = open_db(home.path()).await;
    let state: String = sqlx::query_scalar(
        "SELECT state FROM task_planner_calls WHERE task_id=? AND stage='phase_plan'",
    )
    .bind(&task_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(state, "needs_attention");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        mock.requests.lock().unwrap().len(),
        planner_requests,
        "restart must not replay an uncertain model call"
    );
    mock.planner_release.add_permits(1);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let after = server.api.get(&format!("/api/tasks/{task_id}")).await;
    assert_eq!(after["state"], "needs_attention");
    assert!(after["phases"][0]["workflowId"].is_null());
    evidence.record("restart_recovery", after);
    let repair = server.api.post("/api/tasks",json!({"commandId":"restart-child-create","expectedVersion":0,"title":"recover interrupted node","request":"Recover only after uncertain effects have been reconciled.","criteria":["The artifact has check evidence."],"projectId":project["id"],"preferredProcessId":"implementation"})).await;
    let repair_id = repair["id"].as_str().unwrap();
    mock.block_recovery_node
        .store(true, std::sync::atomic::Ordering::SeqCst);
    server
        .api
        .post(
            &format!("/api/tasks/{repair_id}/commands"),
            json!({"commandId":"start","expectedVersion":0,"action":"start"}),
        )
        .await;
    tokio::time::timeout(Duration::from_secs(15), mock.node_started.acquire())
        .await
        .expect("node start barrier")
        .unwrap()
        .forget();
    let running = server.api.get(&format!("/api/tasks/{repair_id}")).await;
    let work = running["phases"][0]["workflowId"].as_str().unwrap();
    server.kill().await;
    server = start_server_with_env(
        home.path(),
        port,
        SECRET,
        &[("RUSHDINO_ASSETS_BASE", &asset_base)],
    )
    .await;
    let interrupted = wait_for_state(&server.api, repair_id, "needs_attention").await;
    let unknown = server.api.get(&format!("/api/workflows/{work}")).await;
    assert!(
        unknown["attempts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|attempt| attempt["status"] == "unknown"),
        "restart must preserve uncertainty: {unknown}"
    );
    let calls_before = *mock
        .planner_calls
        .lock()
        .unwrap()
        .get("recover interrupted node")
        .unwrap();
    let (status, body) = server.api.call(reqwest::Method::POST, &format!("/api/tasks/{repair_id}/commands"),Some(json!({"commandId":"unsafe-resume","expectedVersion":interrupted["version"],"action":"resume"}))).await;
    assert_eq!(status, reqwest::StatusCode::CONFLICT, "{body}");
    assert_eq!(
        *mock
            .planner_calls
            .lock()
            .unwrap()
            .get("recover interrupted node")
            .unwrap(),
        calls_before,
        "unknown effects must not reach the planner"
    );
    evidence.record(
        "unknown_effects_block_repair",
        json!({"task":interrupted,"execution":unknown}),
    );
    mock.node_release.add_permits(1);
    let reconciled = server.api.post(&format!("/api/workflows/{work}/commands"),json!({"action":"reconcile","commandId":"acknowledge-effects","expectedVersion":unknown["workflowVersion"]})).await;
    let resume = json!({"commandId":"safe-resume","expectedVersion":interrupted["version"],"action":"resume"});
    server
        .api
        .post(&format!("/api/tasks/{repair_id}/commands"), resume.clone())
        .await;
    let replay = server
        .api
        .post(&format!("/api/tasks/{repair_id}/commands"), resume)
        .await;
    assert_eq!(replay["replayed"], true);
    let repaired = wait_for_state(&server.api, repair_id, "completed").await;
    let original = server.api.get(&format!("/api/workflows/{work}")).await;
    assert_eq!(original["state"], "failed");
    assert_eq!(
        original["attempts"].as_array().unwrap().len(),
        1,
        "restart recovery must not repeat the original side effects"
    );
    assert_eq!(repaired["phaseCount"], 2);
    evidence.record(
        "reconciled_child_plans_new_repair",
        json!({"task":repaired,"originalExecution":original,"reconciliation":reconciled}),
    );
    evidence.snapshot(&pool).await;
    pool.close().await;
    server.kill().await;
    llm.stop().await;
}

#[tokio::test]
async fn project_deletion_requires_terminal_tasks_and_keeps_task_history() {
    let home = tempfile::tempdir().expect("temporary runtime home");
    let mut harness = Harness::start(home.path()).await;
    let mut evidence = Evidence::new(
        "task_processes_project_deletion",
        "task_processes::project_deletion_requires_terminal_tasks_and_keeps_task_history",
    );
    let workspace = home.path().join("deletion-workspace");
    std::fs::create_dir_all(&workspace).expect("create Project workspace");
    let project = harness
        .api
        .post(
            "/api/projects",
            json!({"name":"Task deletion Project","path":workspace.to_string_lossy()}),
        )
        .await;
    let project_id = project["id"].as_str().expect("Project ID").to_owned();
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
                "projectId":project_id.clone(),
                "preferredProcessId":"analysis"
            }),
        )
        .await;
    let task_id = task["id"].as_str().expect("Task ID").to_owned();
    harness
        .mock
        .block_first_planner_for("task deletion lifecycle");
    harness
        .api
        .post(
            &format!("/api/tasks/{task_id}/commands"),
            json!({"commandId":"delete-task-start","expectedVersion":0,"action":"start"}),
        )
        .await;
    tokio::time::timeout(
        Duration::from_secs(15),
        harness.mock.planner_started.acquire(),
    )
    .await
    .expect("planner barrier timed out")
    .expect("planner reached provider")
    .forget();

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
    evidence
        .snapshot(harness.state.as_ref().unwrap().pool().as_ref())
        .await;
    harness.app_server.stop().await;
    harness.llm_server.stop().await;
}

#[tokio::test]
async fn task_rejects_usd_budgets_and_carries_no_spend_field() {
    let home = tempfile::tempdir().expect("temporary runtime home");
    let mut harness = Harness::start(home.path()).await;
    let workspace = home.path().join("cost-workspace");
    std::fs::create_dir_all(&workspace).expect("create Project workspace");
    let project = harness
        .api
        .post(
            "/api/projects",
            json!({"name":"Task cost Project","path":workspace.to_string_lossy()}),
        )
        .await;
    let input = json!({
        "commandId": "cost-create",
        "expectedVersion": 0,
        "title": "repair planner stays invalid",
        "request": "Stop for attention after priced planner calls.",
        "criteria": ["The Task reports what it cost."],
        "projectId": project["id"],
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

    harness.app_server.stop().await;
    harness.llm_server.stop().await;
}
