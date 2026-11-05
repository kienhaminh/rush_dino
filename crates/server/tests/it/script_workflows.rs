//! Scripted Workflow processes run only from an approved catalog version and
//! expose their actual script and validator results through the public APIs.
//!
//! Evidence is written under `$CARGO_TARGET_TMPDIR/project_pm/script_workflows/`.
use crate::support::{
    self,
    project_evidence::Evidence,
    signed::{OwnedServer, Signed},
};
use reqwest::{Method, StatusCode};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    init, AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use sqlx::Row;
use std::{path::PathBuf, time::Duration};
use tempfile::TempDir;

const SECRET: &str = "script-workflows-test-secret";
pub(super) const FIXED_CRITERION: &str = "The fixed script chain produces verified output.";
const AGENT_CRITERION: &str = "The agent session writes verified workspace evidence.";
const AGENT_PROOF: &str = "workflow-agent-proof";
const AGENT_PROOF_FILE: &str = "agent-proof.txt";
const ADAPTIVE_PROCESS_CRITERION: &str = "The adaptive workflow checks all admitted batches.";
const ADAPTIVE_TASK_CRITERION: &str = "The requested deliverable is supported by both batches.";
const ADAPTIVE_FIRST_CRITERION: &str = "The first batch records discovery evidence.";
const ADAPTIVE_SECOND_CRITERION: &str = "The second batch records follow-up evidence.";
const ADAPTIVE_MARKER: &str = "adaptive-first-batch-proof";
struct Harness {
    _home: TempDir,
    _workspace: TempDir,
    api: Signed,
    state: rushdino_server::AppState,
    server: OwnedServer,
    planner: Option<OwnedServer>,
    /// The bodies the script planner received, in order.
    planned: std::sync::Arc<std::sync::Mutex<Vec<Value>>>,
}

impl Harness {
    async fn start() -> Self {
        Self::start_with(true, None).await
    }

    /// RushDino's agent for `agent.run` answers through `turn`: a tool call
    /// `{"tool", "args"}` or a final `{"text"}`.
    async fn start_with_agent(turn: fn(&Value) -> Value) -> Self {
        let planned = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = planned.clone();
        let llm = OwnedServer::start(crate::support::responses_mock::routes(axum::routing::post(
            move |axum::Json(body): axum::Json<Value>| {
                // Requests without tools, such as Dino's report, are not the agent's turns.
                let reply = if body["tools"]
                    .as_array()
                    .is_some_and(|tools| !tools.is_empty())
                {
                    seen.lock().unwrap().push(body.clone());
                    turn(&body)
                } else {
                    json!({"text": "The workflow finished."})
                };
                std::future::ready(agent_sse(&reply))
            },
        )))
        .await;
        let mut harness = Self::start_with(true, Some(&llm.base)).await;
        harness.planner = Some(llm);
        harness.planned = planned;
        harness
    }

    async fn start_without_process_backend() -> Self {
        Self::start_with(false, None).await
    }

    /// The script planner (PM) answers its requests with `replies` in turn, cycling.
    async fn start_with_planner_replies(replies: Vec<String>) -> Self {
        let planned = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = planned.clone();
        let planner = OwnedServer::start(crate::support::responses_mock::routes(
            axum::routing::post(move |axum::Json(body): axum::Json<Value>| {
                let mut seen = seen.lock().unwrap();
                // Dino's report of a finished Workflow is not a planner call.
                if planner_user_text(&body).starts_with("You are Dino, the user's assistant.") {
                    return std::future::ready(planner_sse("The workflow did not finish."));
                }
                let reply = replies[seen.len() % replies.len()].clone();
                seen.push(body);
                std::future::ready(planner_sse(&reply))
            }),
        ))
        .await;
        let mut harness = Self::start_with(true, Some(&planner.base)).await;
        harness.planner = Some(planner);
        harness.planned = planned;
        harness
    }

    async fn start_with(process_backend: bool, planner_base: Option<&str>) -> Self {
        let home = tempfile::tempdir().expect("temporary runtime home");
        init::ensure_rushdino_dir_at(home.path()).expect("initialize isolated runtime home");
        let mut config = AppConfig::load_from_path(&home.path().join("config.toml"))
            .expect("load isolated config");
        config.commands.process.enabled = process_backend;
        let supervisor = crate::support::supervisor_helper();
        config.commands.process.supervisor_path = Some(supervisor);
        let mut credentials = CredentialsConfig {
            api_secret: Some(SECRET.to_owned()),
            ..Default::default()
        };
        if let Some(base) = planner_base {
            config.profiles = vec![ProviderProfile {
                id: "script-planner-mock".to_owned(),
                name: "script-planner-mock".to_owned(),
                provider_kind: Provider::OpenAI,
                auth_method: AuthMethod::ApiKey,
                base_url: Some(format!("{base}/v1")),
            }];
            config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
                profile_id: "script-planner-mock".to_owned(),
                model: "gpt-4.1".to_owned(),
            });
            credentials.profiles.insert(
                "script-planner-mock".to_owned(),
                ProfileSecrets {
                    api_key: Some("script-planner-test-key".to_owned()),
                    ..Default::default()
                },
            );
        }
        let (app, state) =
            crate::support::build_test_app_with_state(home.path(), config, credentials).await;
        let server = OwnedServer::start(app).await;
        let api = Signed::new(server.base.clone(), SECRET);
        Self {
            _home: home,
            _workspace: tempfile::tempdir()
                .expect("isolated Project workspace outside runtime home"),
            api,
            state,
            server,
            planner: None,
            planned: Default::default(),
        }
    }

    async fn project(&self, name: &str) -> String {
        let workspace = self._workspace.path();
        let project = self
            .api
            .post(
                "/api/projects",
                json!({"name": name, "path": workspace.to_string_lossy()}),
            )
            .await;
        project["id"].as_str().expect("Project ID").to_owned()
    }

    async fn stop(&mut self) {
        self.server.stop().await;
        if let Some(planner) = &mut self.planner {
            planner.stop().await;
        }
    }
}

fn planner_sse(content: &str) -> String {
    let chunk = json!({
        "id": "script-planner-test",
        "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": content}, "finish_reason": "stop"}]
    });
    let usage = json!({
        "id": "script-planner-test",
        "object": "chat.completion.chunk",
        "choices": [],
        "usage": {"prompt_tokens": 100, "completion_tokens": 30, "total_tokens": 130}
    });
    format!("data: {chunk}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

fn agent_sse(turn: &Value) -> String {
    let chunk = match turn.get("tool") {
        Some(tool) => json!({
            "id": "workflow-agent-test",
            "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"tool_calls": [{
                "index": 0,
                "id": "call_workflow_agent",
                "type": "function",
                "function": {"name": tool, "arguments": turn["args"].to_string()}
            }]}, "finish_reason": "tool_calls"}]
        }),
        None => json!({
            "id": "workflow-agent-test",
            "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"content": turn["text"]}, "finish_reason": "stop"}]
        }),
    };
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

/// Whether the agent request already carries a tool result, so its next turn is the answer.
fn agent_has_tool_result(body: &Value) -> bool {
    body["messages"]
        .as_array()
        .is_some_and(|messages| messages.iter().any(|m| m["role"] == "tool"))
}

/// The agent writes the proof file, then answers with the proof.
fn proof_agent(body: &Value) -> Value {
    if agent_has_tool_result(body) {
        json!({"text": AGENT_PROOF})
    } else {
        json!({"tool": "write", "args": {"path": AGENT_PROOF_FILE, "content": AGENT_PROOF}})
    }
}

/// The agent writes the environment's id where the prototype runs, then reports the id and URL
/// its prompt named.
fn environment_agent(body: &Value) -> Value {
    let system = body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["role"] == "system" || m["role"] == "developer")
        .filter_map(|m| m["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let fact = |name: &str| {
        system
            .lines()
            .find_map(|line| line.strip_prefix(&format!("- {name}=")))
            .unwrap_or_default()
            .to_owned()
    };
    if agent_has_tool_result(body) {
        json!({"text": format!("{} {}", fact("RUSHDINO_ENV_ID"), fact("RUSHDINO_ENV_URL"))})
    } else {
        json!({"tool": "write", "args": {"path": "prototype.txt", "content": fact("RUSHDINO_ENV_ID")}})
    }
}

fn closed_object(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false
    })
}

fn node_validator(node_id: &str, criterion: &str, condition: &str, evidence: &str) -> Value {
    json!({
        "source": format!(
            "const candidate = input.value; const passed = {condition}; return {{passed, summary: passed ? 'Candidate verified.' : 'Candidate did not meet the criterion.', criteria: input.criteria.map(criterion => ({{criterion, passed, evidence: [{{nodeId: '{node_id}', quote: {evidence}}}]}}))}};"
        ),
        "criteria": [criterion]
    })
}

pub(super) fn fixed_graph(seed_value: &str) -> Value {
    let seed_schema = closed_object(
        json!({
            "token": {"type": "string"},
            "taskId": {"type": "string"},
            "taskRequest": {"type": "string"},
            "taskCriteria": {"type": "array", "items": {"type": "string"}}
        }),
        &["token", "taskId", "taskRequest", "taskCriteria"],
    );
    let result_schema = closed_object(json!({"result": {"type": "string"}}), &["result"]);
    json!({
        "schemaVersion": 4,
        "objective": "Run a deterministic, verified script chain",
        "criteria": [FIXED_CRITERION],
        "maxConcurrency": 1,
        "nodes": [
            {
                "id": "seed",
                "capability": "script",
                "instructions": "Produce a source token for the next node.",
                "dependsOn": [],
                "inputs": [],
                "outputs": [],
                "timeoutSeconds": 60,
                "maxAttempts": 1,
                "script": {"source": format!("const task = rd.context.workflow.task; return {{token: {}, taskId: task.id, taskRequest: task.request, taskCriteria: task.criteria}};", serde_json::to_string(seed_value).unwrap())},
                "validator": node_validator("seed", FIXED_CRITERION, &format!("candidate.token === {}", serde_json::to_string(seed_value).unwrap()), &serde_json::to_string(seed_value).unwrap()),
                "inputSchema": closed_object(json!({}), &[]),
                "outputSchema": seed_schema
            },
            {
                "id": "consume",
                "capability": "script",
                "instructions": "Consume the validated source token and produce the result.",
                "dependsOn": ["seed"],
                "inputs": [],
                "outputs": [],
                "timeoutSeconds": 60,
                "maxAttempts": 1,
                "script": {"source": "return {result: input.token + ':consumed'};"},
                "validator": node_validator("consume", FIXED_CRITERION, "candidate.result === 'fixed-source-proof:consumed'", "'fixed-source-proof:consumed'"),
                "inputSchema": closed_object(json!({"token": {"type": "string"}}), &["token"]),
                "outputSchema": result_schema
            }
        ],
        "edges": [{
            "from": "seed",
            "to": "consume",
            "mappings": [{"fromPointer": "/token", "toPointer": "/token"}]
        }],
        "validator": {
            "source": "const outputs = input.inputs.outputs; const passed = outputs.consume.includes('fixed-source-proof:consumed'); return {passed, summary: passed ? 'The chain output is verified.' : 'The chain output is missing.', criteria: input.criteria.map(criterion => ({criterion, passed, evidence: [{nodeId: 'consume', quote: 'fixed-source-proof:consumed'}]}))};",
            "criteria": [FIXED_CRITERION]
        }
    })
}

fn agent_graph() -> Value {
    let output_schema = closed_object(
        json!({
            "agent": {"type": "string"},
            "status": {"type": "string"},
            "result": {"type": "string"},
            "changedFiles": {"type": "array", "items": {"type": "string"}}
        }),
        &["agent", "status", "result", "changedFiles"],
    );
    let source = format!(
        "const workflow = rd.context.workflow; const receipt = await rd.call('agent.run', {{prompt: 'Write {AGENT_PROOF} to {AGENT_PROOF_FILE}.', workspaceId: workflow.workspaceId, timeoutSecs: 30, modelTier: 'deep'}}); if (receipt.status !== 'succeeded' || receipt.data.status !== 'succeeded') throw new Error('agent session did not succeed: ' + JSON.stringify(receipt)); return receipt.data;"
    );
    let node_condition = format!(
        "candidate.agent === 'ankylo' && candidate.status === 'succeeded' && candidate.result === {} && candidate.changedFiles.includes({})",
        serde_json::to_string(AGENT_PROOF).unwrap(),
        serde_json::to_string(AGENT_PROOF_FILE).unwrap()
    );
    let final_validator = format!(
        "const candidate = JSON.parse(input.inputs.outputs.agent_run); const passed = candidate.status === 'succeeded' && candidate.result === {}; return {{passed, summary: passed ? 'The agent session wrote the expected workspace proof.' : 'The agent session did not return verified workspace evidence.', criteria: input.criteria.map(criterion => ({{criterion, passed, evidence: [{{nodeId: 'agent_run', quote: {}}}]}}))}};",
        serde_json::to_string(AGENT_PROOF).unwrap(),
        serde_json::to_string(AGENT_PROOF).unwrap()
    );
    json!({
        "schemaVersion": 4,
        "objective": "Return verified output from a Workflow-bound agent session",
        "criteria": [AGENT_CRITERION],
        "maxConcurrency": 1,
        "nodes": [{
            "id": "agent_run",
            "capability": "script",
            "instructions": "Have RushDino's agent write the proof in the Project workspace.",
            "dependsOn": [],
            "inputs": [],
            "outputs": [],
            "timeoutSeconds": 60,
            "maxAttempts": 1,
            "script": {"source": source},
            "validator": node_validator(
                "agent_run",
                AGENT_CRITERION,
                &node_condition,
                &serde_json::to_string(AGENT_PROOF).unwrap()
            ),
            "inputSchema": closed_object(json!({}), &[]),
            "outputSchema": output_schema
        }],
        "edges": [],
        "validator": {
            "source": final_validator,
            "criteria": [AGENT_CRITERION]
        }
    })
}

pub(super) fn process_body(expected_version: u64, graph: Value, criterion: &str) -> Value {
    json!({
        "expectedVersion": expected_version,
        "name": "Fixed script chain",
        "purpose": "Prove that an approved graph can run without a model.",
        "instructions": "Run the approved script graph and retain its validation evidence.",
        "completionCriteria": [criterion],
        "enabled": true,
        "maxNodes": 4,
        "mode": "fixed",
        "graph": graph.clone(),
        "validator": graph["validator"]
    })
}

fn adaptive_final_validator(should_pass: bool) -> Value {
    let source = format!(
        "const outputs = input.inputs.outputs; const prior = outputs.batch0_discovery || outputs.discovery || ''; const followup = outputs.followup || ''; const criteriaPresent = input.criteria.includes({process_criterion}) && input.criteria.includes({task_criterion}); const priorPresent = typeof prior === 'string' && prior.includes({marker}); const followupPresent = typeof followup === 'string' && followup.includes({followup_marker}); const ready = criteriaPresent && priorPresent && followupPresent; const passed = ready && {should_pass}; const summary = !ready ? 'The validator did not receive all criteria and batch outputs.' : (passed ? 'All batch outputs support the Task criteria.' : 'All batch outputs were present, but the final validator rejected them.'); const evidence = []; if (priorPresent) evidence.push({{nodeId: outputs.batch0_discovery ? 'batch0_discovery' : 'discovery', quote: {marker}}}); if (followupPresent) evidence.push({{nodeId: 'followup', quote: {followup_marker}}}); return {{passed, summary, criteria: input.criteria.map(criterion => ({{criterion, passed, evidence}}))}};",
        process_criterion = serde_json::to_string(ADAPTIVE_PROCESS_CRITERION).unwrap(),
        task_criterion = serde_json::to_string(ADAPTIVE_TASK_CRITERION).unwrap(),
        marker = serde_json::to_string(ADAPTIVE_MARKER).unwrap(),
        followup_marker = serde_json::to_string(&format!("{ADAPTIVE_MARKER}:followup")).unwrap(),
        should_pass = should_pass,
    );
    json!({
        "source": source,
        "criteria": [ADAPTIVE_PROCESS_CRITERION]
    })
}

fn adaptive_followup_graph(with_process_child: bool) -> Value {
    let followup_evidence = format!("{ADAPTIVE_MARKER}:followup");
    let mut output_properties = json!({
        "checked": {"type": "string"},
        "taskId": {"type": "string"},
        "taskRequest": {"type": "string"},
        "taskCriteria": {"type": "array", "items": {"type": "string"}},
        "priorDiscoverySummary": {"type": "string"}
    });
    let mut output_required = vec![
        "checked",
        "taskId",
        "taskRequest",
        "taskCriteria",
        "priorDiscoverySummary",
    ];
    if with_process_child {
        output_properties["childExecutionId"] = json!({"type": "string"});
        output_required.push("childExecutionId");
    }
    json!({
        "schemaVersion": 4,
        "objective": "Verify the follow-up indicated by discovery evidence",
        "criteria": [ADAPTIVE_SECOND_CRITERION],
        "maxConcurrency": 1,
        "nodes": [{
            "id": "followup",
            "capability": "script",
            "instructions": "Run the generated follow-up check against the discovery evidence.",
            "dependsOn": [],
            "inputs": [],
            "outputs": [],
            "timeoutSeconds": 60,
            "maxAttempts": 1,
            "script": {"source": "return {checked: 'placeholder'};"},
            "validator": node_validator(
                "followup",
                ADAPTIVE_SECOND_CRITERION,
                &format!("candidate.checked === {}", serde_json::to_string(&followup_evidence).unwrap()),
                &serde_json::to_string(&followup_evidence).unwrap()
            ),
            "inputSchema": closed_object(json!({}), &[]),
            "outputSchema": closed_object(output_properties, &output_required)
        }],
        "edges": [],
        "validator": {
            "source": format!(
                "const outputs = input.inputs.outputs; const passed = outputs.followup.includes({}); return {{passed, summary: passed ? 'Follow-up evidence is present.' : 'Follow-up evidence is missing.', criteria: input.criteria.map(criterion => ({{criterion, passed, evidence: [{{nodeId: 'followup', quote: {}}}]}}))}};",
                serde_json::to_string(&followup_evidence).unwrap(),
                serde_json::to_string(&followup_evidence).unwrap()
            ),
            "criteria": [ADAPTIVE_SECOND_CRITERION]
        }
    })
}

fn adaptive_initial_graph(with_process_child: bool) -> Value {
    let followup_graph = adaptive_followup_graph(with_process_child);
    let serialized_followup_graph =
        serde_json::to_string(&followup_graph.to_string()).expect("encode continuation graph");
    let serialized_marker = serde_json::to_string(ADAPTIVE_MARKER).expect("encode marker");
    let discovery_output_schema = closed_object(
        json!({
            "summary": {"type": "string"},
            "continuation": {
                "type": "object",
                "properties": {
                    "graph": {"type": "object"},
                    "reason": {"type": "string"}
                },
                "required": ["graph", "reason"],
                "additionalProperties": false
            }
        }),
        &["summary", "continuation"],
    );
    let followup_source = if with_process_child {
        format!(
            "const run = await rd.call('exec.process', {{workspaceId: rd.context.workflow.workspaceId, argv: ['/bin/sleep', '30'], timeoutMs: 60000, mode: 'oneshot'}}); if (run.status !== 'accepted') throw new Error('child process was not accepted'); await rd.call('execution.wait', {{executionId: run.executionId, cursor: 1000000, timeoutMs: 30000}}); const workflow = rd.context.workflow; const prior = JSON.parse(workflow.previousOutputs.batch0_discovery); return {{checked: {serialized_marker} + ':followup', taskId: workflow.task.id, taskRequest: workflow.task.request, taskCriteria: workflow.task.criteria, priorDiscoverySummary: prior.summary, childExecutionId: run.executionId}};"
        )
    } else {
        format!(
            "const workflow = rd.context.workflow; const prior = JSON.parse(workflow.previousOutputs.batch0_discovery); return {{checked: {serialized_marker} + ':followup', taskId: workflow.task.id, taskRequest: workflow.task.request, taskCriteria: workflow.task.criteria, priorDiscoverySummary: prior.summary}};"
        )
    };
    let serialized_followup_source =
        serde_json::to_string(&followup_source).expect("encode follow-up source");
    let script = format!(
        "const nextGraph = JSON.parse({serialized_followup_graph}); const evidence = {serialized_marker}; nextGraph.nodes[0].script.source = {serialized_followup_source}; return {{summary: evidence, continuation: {{graph: nextGraph, reason: 'Follow up on the concrete discovery output.'}}}};"
    );
    json!({
        "schemaVersion": 4,
        "objective": "Discover evidence and add a follow-up check when it is warranted",
        "criteria": [ADAPTIVE_FIRST_CRITERION],
        "maxConcurrency": 1,
        "nodes": [{
            "id": "discovery",
            "capability": "script",
            "instructions": "Record discovery evidence and generate a follow-up graph from it.",
            "dependsOn": [],
            "inputs": [],
            "outputs": [],
            "timeoutSeconds": 60,
            "maxAttempts": 1,
            "script": {"source": script},
            "validator": node_validator(
                "discovery",
                ADAPTIVE_FIRST_CRITERION,
                &format!("candidate.summary === {}", serialized_marker),
                &serialized_marker
            ),
            "inputSchema": closed_object(json!({}), &[]),
            "outputSchema": discovery_output_schema
        }],
        "edges": [],
        "validator": {
            "source": format!(
                "const outputs = input.inputs.outputs; const passed = outputs.discovery.includes({serialized_marker}); return {{passed, summary: passed ? 'Discovery evidence is present.' : 'Discovery evidence is missing.', criteria: input.criteria.map(criterion => ({{criterion, passed, evidence: [{{nodeId: 'discovery', quote: {serialized_marker}}}]}}))}};"
            ),
            "criteria": [ADAPTIVE_FIRST_CRITERION]
        }
    })
}

fn adaptive_process_body(graph: Value, validator: Value) -> Value {
    json!({
        "expectedVersion": 0,
        "name": "Adaptive evidence follow-up",
        "purpose": "Use verified discovery output to add the next script batch.",
        "instructions": "Keep the Task criteria and validate the completed batches together.",
        "completionCriteria": [ADAPTIVE_PROCESS_CRITERION],
        "enabled": true,
        "maxNodes": 2,
        "mode": "adaptive",
        "graph": graph,
        "validator": validator
    })
}

async fn create_task(api: &Signed, project_id: &str, process_id: &str, key: &str) -> Value {
    api.post(
        "/api/tasks",
        json!({
            "commandId": format!("{key}-create"),
            "expectedVersion": 0,
            "title": "Run approved fixed script chain",
            "request": "Run the fixed process and preserve the exact validated output.",
            "criteria": [FIXED_CRITERION],
            "projectId": project_id,
            "workflowSelection": "pinned",
            "preferredProcessId": process_id
        }),
    )
    .await
}

async fn create_agent_task(api: &Signed, project_id: &str, process_id: &str, key: &str) -> Value {
    api.post(
        "/api/tasks",
        json!({
            "commandId": format!("{key}-create"),
            "expectedVersion": 0,
            "title": "Run a Workflow-bound agent session",
            "request": "Write the workspace proof file and return its exact contents.",
            "criteria": [AGENT_CRITERION],
            "projectId": project_id,
            "workflowSelection": "pinned",
            "preferredProcessId": process_id
        }),
    )
    .await
}

async fn create_adaptive_task(
    api: &Signed,
    project_id: &str,
    process_id: &str,
    key: &str,
) -> Value {
    api.post(
        "/api/tasks",
        json!({
            "commandId": format!("{key}-create"),
            "expectedVersion": 0,
            "title": "Continue adaptive script workflow from evidence",
            "request": "Run the adaptive process and assess its result against the Task criterion.",
            "criteria": [ADAPTIVE_TASK_CRITERION],
            "projectId": project_id,
            "workflowSelection": "adaptive",
            "preferredProcessId": process_id
        }),
    )
    .await
}

async fn wait_for_task_terminal(api: &Signed, task_id: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let task = api.get(&format!("/api/tasks/{task_id}")).await;
            if matches!(
                task["state"].as_str(),
                Some("completed" | "needs_attention" | "failed" | "cancelled")
            ) {
                return task;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("Task {task_id} did not settle"))
}

fn attempt<'a>(workflow: &'a Value, node_id: &str) -> &'a Value {
    workflow["attempts"]
        .as_array()
        .expect("Workflow attempts")
        .iter()
        .find(|attempt| attempt["nodeId"] == node_id)
        .unwrap_or_else(|| panic!("missing {node_id} attempt: {workflow}"))
}

fn verification_report(workflow: &Value) -> Value {
    serde_json::from_str(
        attempt(workflow, "__verify")["output"]
            .as_str()
            .expect("verification attempt output"),
    )
    .expect("canonical verification report JSON")
}

async fn script_audit(h: &Harness, workflow_id: &str) -> Value {
    let bindings = sqlx::query(
        "SELECT attempt_id,stage,execution_id,state,task_id,outcome_json \
         FROM workflow_script_bindings WHERE work_id=? ORDER BY created_at",
    )
    .bind(workflow_id)
    .fetch_all(h.state.pool().as_ref())
    .await
    .expect("query workflow script bindings")
    .into_iter()
    .map(|row| {
        json!({
            "attemptId": row.get::<String, _>("attempt_id"),
            "stage": row.get::<String, _>("stage"),
            "executionId": row.get::<Option<String>, _>("execution_id"),
            "state": row.get::<String, _>("state"),
            "taskId": row.get::<String, _>("task_id"),
            "outcomeJson": row.get::<Option<String>, _>("outcome_json"),
        })
    })
    .collect::<Vec<_>>();
    let calls = sqlx::query(
        "SELECT c.execution_id,c.sequence,c.request_id,c.command_id,c.status,c.error_code, \
         c.invocation_id,c.child_execution_id,c.replayed,c.settled_at \
         FROM command_script_calls c WHERE c.execution_id IN ( \
           SELECT execution_id FROM workflow_script_bindings \
           WHERE work_id=? AND execution_id IS NOT NULL \
         ) ORDER BY c.execution_id,c.sequence",
    )
    .bind(workflow_id)
    .fetch_all(h.state.pool().as_ref())
    .await
    .expect("query workflow script calls")
    .into_iter()
    .map(|row| {
        json!({
            "executionId": row.get::<String, _>("execution_id"),
            "sequence": row.get::<i64, _>("sequence"),
            "requestId": row.get::<String, _>("request_id"),
            "commandId": row.get::<String, _>("command_id"),
            "status": row.get::<String, _>("status"),
            "errorCode": row.get::<Option<String>, _>("error_code"),
            "invocationId": row.get::<Option<String>, _>("invocation_id"),
            "childExecutionId": row.get::<Option<String>, _>("child_execution_id"),
            "replayed": row.get::<bool, _>("replayed"),
            "settledAt": row.get::<Option<String>, _>("settled_at"),
        })
    })
    .collect::<Vec<_>>();
    json!({"scriptBindings": bindings, "commandScriptCalls": calls})
}

async fn process_child_audit(h: &Harness, script_execution_id: &str) -> Option<Value> {
    let row = sqlx::query(
        "SELECT c.command_id,c.status,c.child_execution_id,c.replayed,e.state AS child_state,e.cleanup \
         FROM command_script_calls c LEFT JOIN command_executions e ON e.id=c.child_execution_id \
         WHERE c.execution_id=? AND c.command_id='exec.process' ORDER BY c.sequence DESC LIMIT 1",
    )
    .bind(script_execution_id)
    .fetch_optional(h.state.pool().as_ref())
    .await
    .expect("query process child audit");
    row.map(|row| {
        json!({
            "commandId": row.get::<String, _>("command_id"),
            "status": row.get::<String, _>("status"),
            "executionId": row.get::<Option<String>, _>("child_execution_id"),
            "replayed": row.get::<bool, _>("replayed"),
            "state": row.get::<Option<String>, _>("child_state"),
            "cleanup": row.get::<Option<String>, _>("cleanup"),
        })
    })
}

async fn wait_for_running_process_child(
    h: &Harness,
    task_id: &str,
) -> (Value, Value, String, Value) {
    let result = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let task = h.api.get(&format!("/api/tasks/{task_id}")).await;
            let phase = task["phases"].as_array().and_then(|phases| phases.first());
            let batch = phase
                .and_then(|phase| phase["batches"].as_array())
                .and_then(|batches| batches.get(1));
            if let Some(workflow_id) = batch.and_then(|batch| batch["workflowId"].as_str()) {
                let (status, workflow) = h
                    .api
                    .call(Method::GET, &format!("/api/workflows/{workflow_id}"), None)
                    .await;
                if status == StatusCode::NOT_FOUND {
                    // The batch row is visible before its Workflow becomes readable.
                } else {
                    assert!(
                        status.is_success(),
                        "GET workflow {workflow_id}: {status} {workflow}"
                    );
                    if let Some(followup) = workflow["attempts"]
                        .as_array()
                        .and_then(|attempts| attempts.iter().find(|a| a["nodeId"] == "followup"))
                    {
                        if let Some(script_execution_id) = followup["scriptExecutions"]
                            .as_array()
                            .and_then(|executions| executions.first())
                            .filter(|execution| execution["state"] == "running")
                            .and_then(|execution| execution["executionId"].as_str())
                        {
                            let script_execution_id = script_execution_id.to_owned();
                            if let Some(child) = process_child_audit(h, &script_execution_id).await
                            {
                                if child["state"] == "running" {
                                    return (task, workflow, script_execution_id, child);
                                }
                            }
                        }
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await;
    if let Ok(result) = result {
        return result;
    }
    let task = h.api.get(&format!("/api/tasks/{task_id}")).await;
    let mut evidence = Evidence::new(
        "script_workflows_cancel",
        "script_workflows::cancelling_adaptive_second_batch_waits_for_script_and_child_settlement",
    );
    evidence.record("process_start_timeout", task.clone());
    evidence.snapshot(h.state.pool().as_ref()).await;
    panic!("Task {task_id} did not start a process in its second batch: {task}")
}

async fn wait_for_cancellation_audit(
    h: &Harness,
    task_id: &str,
    workflow_id: &str,
    script_execution_id: &str,
) -> (Value, Value, Value) {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let task = h.api.get(&format!("/api/tasks/{task_id}")).await;
            let workflow = h.api.get(&format!("/api/workflows/{workflow_id}")).await;
            let followup = attempt(&workflow, "followup");
            let attempt_state = followup["status"].as_str().unwrap_or_default();
            let child = process_child_audit(h, script_execution_id)
                .await
                .unwrap_or_else(|| panic!("process child audit disappeared: {followup}"));
            let child_state = child["state"].as_str().unwrap_or_default();
            let uncertain = matches!(attempt_state, "running" | "unknown")
                || matches!(child_state, "running" | "cancel_requested" | "unknown");
            if uncertain {
                assert_ne!(
                    task["state"], "cancelled",
                    "Task cannot be cancelled while its script or child process is running/unknown: task={task}, workflow={workflow}, child={child}"
                );
            }
            if task["state"] == "cancelled" {
                assert!(
                    !uncertain,
                    "cancelled Task retained an uncertain execution: task={task}, workflow={workflow}, child={child}"
                );
                return (task, workflow, child);
            }
            if task["state"] == "cancelling" && uncertain && attempt_state == "unknown" {
                // Unknown effects require operator reconciliation; cancellation
                // must remain pending instead of claiming a safe terminal state.
                return (task, workflow, child);
            }
            assert_eq!(
                task["state"], "cancelling",
                "Task left the cancellation lifecycle unexpectedly: {task}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("Task {task_id} cancellation did not settle or expose unknown effects"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn malformed_stored_v4_function_is_settled_without_execution() {
    let mut h = Harness::start().await;
    let _project = h.project("Malformed stored graph").await;
    let pool = h.state.pool();
    let owner: String = sqlx::query_scalar("SELECT operator_id FROM operator WHERE singleton=1")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    let mut graph = fixed_graph("unused");
    graph["nodes"][0]["capability"] = json!("function");
    graph["nodes"][0]["function"] = json!("environment.create");
    graph["nodes"][0]["arguments"] = json!({});
    let typed: rushdino_common::orchestration::WorkflowGraph =
        serde_json::from_value(graph.clone()).unwrap();
    let digest = rushdino_common::orchestration::workflow_graph_digest(&typed).unwrap();
    let now = chrono::Utc::now().to_rfc3339();
    let deadline = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
    let work = uuid::Uuid::new_v4().to_string();
    let revision = uuid::Uuid::new_v4().to_string();
    let limits = json!({"id":"test", "max_attempts":8, "max_wall_time_seconds":3600,
        "max_planning_attempts":1, "max_workflow_nodes":32, "max_output_bytes":65536,
        "max_artifact_bytes":2097152});
    let admission =
        json!({"kind":"workflow_graph", "providerProfileId":"unused", "model":"unused"});
    // Insert both rows atomically so the scheduler only sees the complete stored revision.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("INSERT INTO works (work_id,owner_id,command_id,request,objective,criteria_json,admission_json,budget_limits_json,deadline_at,state,reason,work_version,event_cursor,revision_id,created_at,updated_at) VALUES (?,?,?,'test','test','[]',?, ?,?,'executing','started',1,1,?,?,?)")
        .bind(&work).bind(&owner).bind(&work).bind(admission.to_string()).bind(limits.to_string())
        .bind(&deadline).bind(&revision).bind(&now).bind(&now).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO workflow_revisions (revision_id,owner_id,work_id,ordinal,graph_json,graph_digest,created_at) VALUES (?,?,?,1,?,?,?)")
        .bind(&revision).bind(&owner).bind(&work).bind(graph.to_string()).bind(digest).bind(&now)
        .execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();

    let settled: (String, String) = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let row: (String, String) =
                sqlx::query_as("SELECT state,reason FROM works WHERE work_id=?")
                    .bind(&work)
                    .fetch_one(pool.as_ref())
                    .await
                    .unwrap();
            if row.0 == "failed" {
                break row;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("malformed work must settle");
    assert_eq!(settled.1, "script_node_required");
    let attempt: (String, Option<String>) =
        sqlx::query_as("SELECT status,error FROM workflow_attempts WHERE work_id=?")
            .bind(&work)
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(
        attempt,
        ("failed".into(), Some("script_node_required".into()))
    );
    let effects: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM workflow_environments WHERE workflow_id=?")
            .bind(&work)
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(effects, 0);
    let mut evidence = Evidence::new(
        "script_workflows_malformed_v4",
        "script_workflows::malformed_stored_v4_function_is_settled_without_execution",
    );
    evidence.record("settled", json!({"state": settled.0, "reason": settled.1, "attempt": attempt, "environments": effects}));
    evidence.snapshot(pool.as_ref()).await;
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn approved_fixed_process_runs_its_pinned_script_chain_without_a_provider() {
    let mut h = Harness::start().await;
    let mut evidence = Evidence::new(
        "script_workflows_fixed",
        "script_workflows::approved_fixed_process_runs_its_pinned_script_chain_without_a_provider",
    );
    let project_id = h.project("Script Workflow project").await;
    let graph_v1 = fixed_graph("fixed-source-proof");
    let (created_status, created) = h
        .api
        .call(
            Method::POST,
            "/api/processes",
            Some(process_body(0, graph_v1.clone(), FIXED_CRITERION)),
        )
        .await;
    assert_eq!(created_status, StatusCode::OK, "{created}");
    let process_id = created["id"].as_str().expect("process id").to_owned();
    assert_eq!(created["version"], 1, "{created}");
    assert_eq!(created["reviewState"], "draft", "{created}");
    evidence.record("fixed_process_created_as_draft", created.clone());

    let (stale_approval_status, stale_approval) = h
        .api
        .call(
            Method::POST,
            &format!("/api/processes/{process_id}/approve"),
            Some(json!({"expectedVersion":0})),
        )
        .await;
    assert_eq!(
        stale_approval_status,
        StatusCode::CONFLICT,
        "{stale_approval}"
    );
    evidence.record(
        "stale_approval_refused",
        json!({"status":stale_approval_status.as_u16(),"response":stale_approval}),
    );

    let draft_task = create_task(&h.api, &project_id, &process_id, "draft-fixed").await;
    let draft_task_id = draft_task["id"].as_str().expect("draft task id");
    let (start_status, start_response) = h
        .api
        .call(
            Method::POST,
            &format!("/api/tasks/{draft_task_id}/commands"),
            Some(json!({"commandId":"draft-fixed-start","expectedVersion":0,"action":"start"})),
        )
        .await;
    assert!(
        !start_status.is_success(),
        "a draft script process must not be runnable: {start_response}"
    );
    evidence.record(
        "draft_process_start_refused",
        json!({"status":start_status.as_u16(),"response":start_response}),
    );

    let (approval_status, approved) = h
        .api
        .call(
            Method::POST,
            &format!("/api/processes/{process_id}/approve"),
            Some(json!({"expectedVersion":1})),
        )
        .await;
    assert_eq!(approval_status, StatusCode::OK, "{approved}");
    assert_eq!(approved["reviewState"], "approved", "{approved}");
    evidence.record("fixed_process_approved", approved.clone());

    // An authenticated Telegram Main starts this Task; completion must return to that chat.
    let pool = h.state.pool();
    sqlx::query("INSERT INTO conversations(id,title,source,created_at,updated_at) VALUES('telegram-task-origin','Telegram','telegram','now','now')").execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO telegram_chat_bindings(bot_id,chat_id,user_id,conversation_id,created_at) VALUES(123,456,456,'telegram-task-origin','now')").execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,session_id,conversation_id,title,provider,model,created_at,updated_at) VALUES('telegram-task-run','assistant','running','telegram:123:1','telegram-task-origin','Task origin','openai','gpt-6.1-terra','now','now')").execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO telegram_updates(bot_id,update_id,chat_id,user_id,conversation_id,state,run_id,chat_type,created_at,updated_at) VALUES(123,1,456,456,'telegram-task-origin','running','telegram-task-run','private','now','now')").execute(pool.as_ref()).await.unwrap();
    let token = support::caller_token(
        &h.state,
        rushdino_agent::caller::Caller {
            actor: "main".into(),
            turn: rushdino_agent::caller::Turn::Main,
            run: Some("telegram-task-run".into()),
            conversation: Some("telegram-task-origin".into()),
            session: Some("telegram:123:1".into()),
            ..Default::default()
        },
    );
    let response = reqwest::Client::new().post(format!("{}/api/tasks",h.api.base))
        .header(rushdino_agent::caller_tokens::CALLER_TOKEN_HEADER,token.secret())
        .json(&json!({"commandId":"fixed-v1-create","expectedVersion":0,"title":"Run approved fixed script chain",
            "request":"Run the fixed process and preserve the exact validated output.","criteria":[FIXED_CRITERION],
            "projectId":project_id,"workflowSelection":"pinned","preferredProcessId":process_id}))
        .send().await.unwrap();
    let status = response.status();
    let task: Value = response.json().await.unwrap();
    assert!(status.is_success(), "{task}");
    sqlx::query("UPDATE runtime_runs SET state='completed' WHERE id='telegram-task-run'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let task_id = task["id"].as_str().expect("Task ID").to_owned();
    let (start_status, started) = h
        .api
        .call(
            Method::POST,
            &format!("/api/tasks/{task_id}/commands"),
            Some(json!({"commandId":"fixed-v1-start","expectedVersion":0,"action":"start"})),
        )
        .await;
    assert!(start_status.is_success(), "{started}");

    let graph_v2 = fixed_graph("draft-v2-must-not-replace-v1");
    let (update_status, draft_v2) = h
        .api
        .call(
            Method::PUT,
            &format!("/api/processes/{process_id}"),
            Some(process_body(1, graph_v2, FIXED_CRITERION)),
        )
        .await;
    assert_eq!(update_status, StatusCode::OK, "{draft_v2}");
    assert_eq!(draft_v2["version"], 2, "{draft_v2}");
    assert_eq!(draft_v2["reviewState"], "draft", "{draft_v2}");
    assert_eq!(
        draft_v2["enabled"], true,
        "enablement is independent of review"
    );
    evidence.record("new_catalog_revision_is_a_draft", draft_v2.clone());

    let (stale_update_status, stale_update) = h
        .api
        .call(
            Method::PUT,
            &format!("/api/processes/{process_id}"),
            Some(process_body(1, graph_v1.clone(), FIXED_CRITERION)),
        )
        .await;
    assert_eq!(stale_update_status, StatusCode::CONFLICT, "{stale_update}");
    assert_eq!(
        stale_update["error"], "process_version_conflict",
        "{stale_update}"
    );
    evidence.record(
        "stale_process_update_refused",
        json!({"status":stale_update_status.as_u16(),"response":stale_update}),
    );

    let terminal = wait_for_task_terminal(&h.api, &task_id).await;
    evidence.record("fixed_task_terminal_diagnostics", terminal.clone());
    evidence.snapshot(h.state.pool().as_ref()).await;
    let phase = terminal["phases"]
        .as_array()
        .and_then(|phases| phases.first())
        .expect("fixed process phase");
    assert_eq!(phase["process"]["id"], process_id);
    assert_eq!(phase["process"]["version"], 1, "{phase}");
    assert_eq!(phase["process"]["reviewState"], "approved", "{phase}");

    let workflow_id = phase["workflowId"].as_str().expect("Workflow ID");
    let workflow = h.api.get(&format!("/api/workflows/{workflow_id}")).await;
    evidence.record(
        "fixed_terminal_workflow_diagnostics",
        json!({"task":&terminal,"workflow":&workflow}),
    );
    evidence.snapshot(h.state.pool().as_ref()).await;
    assert_eq!(terminal["state"], "completed", "{terminal}");
    assert_eq!(workflow["state"], "completed", "{workflow}");
    let origin: String = sqlx::query_scalar("SELECT conversation_id FROM works WHERE work_id=?")
        .bind(workflow_id)
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    assert_eq!(origin, "telegram-task-origin");
    let outcomes:Vec<(String,String)>=sqlx::query_as("SELECT n.conversation_id,n.text FROM user_notifications n JOIN messages m ON m.id=n.message_id WHERE m.id=?")
        .bind(format!("task-result-{task_id}")).fetch_all(pool.as_ref()).await.unwrap();
    assert_eq!(outcomes.len(), 1, "{outcomes:?}");
    assert_eq!(outcomes[0].0, "telegram-task-origin");
    assert!(outcomes[0].1.contains("completed"), "{outcomes:?}");
    let child_notifications:i64=sqlx::query_scalar("SELECT count(*) FROM user_notifications n JOIN workflow_result_messages w ON w.message_id=n.message_id WHERE w.work_id=?")
        .bind(workflow_id).fetch_one(pool.as_ref()).await.unwrap();
    assert_eq!(child_notifications, 0);

    assert_eq!(workflow["graph"]["schemaVersion"], 4, "{workflow}");
    assert_eq!(
        workflow["graph"]["nodes"][0]["script"]["source"], graph_v1["nodes"][0]["script"]["source"],
        "the running phase must retain the approved source after the catalog edit"
    );

    let seed = attempt(&workflow, "seed");
    assert_eq!(seed["status"], "succeeded", "{seed}");
    let (source_sha256, redacted):(String,bool)=sqlx::query_as("SELECT a.sha256,a.redacted FROM workflow_script_bindings b JOIN command_scripts s ON s.execution_id=b.execution_id JOIN command_artifacts a ON a.id=s.source_artifact_id WHERE b.attempt_id=? AND b.stage='execute'")
        .bind(seed["attemptId"].as_str()).fetch_one(h.state.pool().as_ref()).await.expect("pinned script source artifact");
    assert_eq!(
        source_sha256,
        rushdino_common::digest::sha256_hex(
            graph_v1["nodes"][0]["script"]["source"]
                .as_str()
                .unwrap()
                .as_bytes()
        ),
        "executable source must retain exact submitted bytes, including token fields"
    );
    assert!(
        !redacted,
        "code must not pass through heuristic artifact rewriting"
    );
    let active_internal:i64=sqlx::query_scalar("SELECT COUNT(*) FROM command_tasks t JOIN workflow_script_bindings b ON b.task_id=t.id WHERE b.work_id=? AND t.state<>'succeeded'").bind(workflow_id).fetch_one(h.state.pool().as_ref()).await.expect("internal script Task settlement");
    assert_eq!(
        active_internal, 0,
        "finished script and validator tasks must not remain active"
    );
    assert_eq!(
        serde_json::from_str::<Value>(seed["output"].as_str().expect("seed output"))
            .expect("seed JSON output"),
        json!({
            "token":"fixed-source-proof",
            "taskId": terminal["id"],
            "taskRequest": terminal["request"],
            "taskCriteria": terminal["criteria"]
        })
    );
    assert_eq!(seed["nodeValidation"]["passed"], true, "{seed}");
    assert_eq!(
        seed["nodeValidation"]["criteria"][0]["criterion"], FIXED_CRITERION,
        "{seed}"
    );
    assert_eq!(
        seed["nodeValidation"]["criteria"][0]["evidence"][0]["quote"], "fixed-source-proof",
        "{seed}"
    );

    let consume = attempt(&workflow, "consume");
    assert_eq!(consume["status"], "succeeded", "{consume}");
    assert_eq!(consume["input"]["token"], "fixed-source-proof", "{consume}");
    assert_eq!(
        serde_json::from_str::<Value>(consume["output"].as_str().expect("consumer output"))
            .expect("consumer JSON output"),
        json!({"result":"fixed-source-proof:consumed"})
    );
    assert_eq!(consume["nodeValidation"]["passed"], true, "{consume}");
    let verification = verification_report(&workflow);
    assert_eq!(verification["passed"], true, "{verification}");
    assert_eq!(
        verification["criteria"][0]["criterion"], FIXED_CRITERION,
        "{verification}"
    );
    evidence.record(
        "fixed_chain_completed_with_pinned_source_and_reports",
        json!({"task":terminal,"workflow":workflow}),
    );
    evidence.snapshot(h.state.pool().as_ref()).await;
    h.stop().await;
}

async fn workflow_pinned_model(h: &Harness, workflow_id: &str) -> String {
    let admission: String =
        sqlx::query_scalar("SELECT admission_json FROM works WHERE work_id = ?")
            .bind(workflow_id)
            .fetch_one(h.state.pool().as_ref())
            .await
            .expect("Workflow admission");
    let admission: Value = serde_json::from_str(&admission).expect("admission JSON");
    admission["model"]
        .as_str()
        .expect("pinned model")
        .to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn workflow_script_rejects_invalid_agent_model_tier() {
    let mut h = Harness::start_with_agent(proof_agent).await;
    let project_id = h.project("Invalid agent tier project").await;
    let mut graph = agent_graph();
    graph["nodes"][0]["script"]["source"] = json!("const result = await rd.call('agent.run', {prompt: 'must not run', workspaceId: rd.context.workflow.workspaceId, modelTier: 'invalid'}); return result;");
    let (status, process) = h
        .api
        .call(
            Method::POST,
            "/api/processes",
            Some(process_body(0, graph, AGENT_CRITERION)),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{process}");
    let process_id = process["id"].as_str().expect("process ID");
    let (status, approved) = h
        .api
        .call(
            Method::POST,
            &format!("/api/processes/{process_id}/approve"),
            Some(json!({"expectedVersion":1})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    let task = create_agent_task(&h.api, &project_id, process_id, "invalid-agent-tier").await;
    let task_id = task["id"].as_str().expect("Task ID");
    start_task(&h.api, task_id, "invalid-agent-tier-start").await;
    let terminal = wait_for_task_terminal(&h.api, task_id).await;
    assert_eq!(terminal["state"], "needs_attention", "{terminal}");
    let workflow_id = terminal["phases"][0]["workflowId"]
        .as_str()
        .expect("Workflow ID");
    let error: Option<String> = sqlx::query_scalar("SELECT c.error_code FROM command_script_calls c JOIN workflow_script_bindings b ON b.execution_id = c.execution_id WHERE b.work_id = ? AND c.command_id = 'agent.run'")
        .bind(workflow_id).fetch_one(h.state.pool().as_ref()).await.expect("agent.run receipt");
    assert_eq!(error.as_deref(), Some("invalid_arguments"));
    assert!(
        h.planned.lock().unwrap().is_empty(),
        "invalid tier started an agent"
    );
    let mut evidence = Evidence::new(
        "script_workflows_invalid_agent_tier",
        "script_workflows::workflow_script_rejects_invalid_agent_model_tier",
    );
    evidence.record(
        "invalid_tier_rejected",
        json!({"task": terminal, "errorCode": error}),
    );
    evidence.snapshot(h.state.pool().as_ref()).await;
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn workflow_script_runs_agent_and_validates_its_edit() {
    let mut h = Harness::start_with_agent(proof_agent).await;
    let mut evidence = Evidence::new(
        "script_workflows_agent_run",
        "script_workflows::workflow_script_runs_agent_and_validates_its_edit",
    );
    let project_id = h.project("Workflow agent project").await;

    let (create_status, process) = h
        .api
        .call(
            Method::POST,
            "/api/processes",
            Some(process_body(0, agent_graph(), AGENT_CRITERION)),
        )
        .await;
    assert_eq!(create_status, StatusCode::OK, "{process}");
    let process_id = process["id"].as_str().expect("agent process ID");
    let (approval_status, approved) = h
        .api
        .call(
            Method::POST,
            &format!("/api/processes/{process_id}/approve"),
            Some(json!({"expectedVersion":1})),
        )
        .await;
    assert_eq!(approval_status, StatusCode::OK, "{approved}");
    assert_eq!(approved["reviewState"], "approved", "{approved}");

    let task = create_agent_task(&h.api, &project_id, process_id, "agent-run").await;
    let task_id = task["id"].as_str().expect("agent Task ID").to_owned();
    let (start_status, started) = h
        .api
        .call(
            Method::POST,
            &format!("/api/tasks/{task_id}/commands"),
            Some(json!({
                "commandId":"agent-run-start",
                "expectedVersion":0,
                "action":"start"
            })),
        )
        .await;
    assert!(start_status.is_success(), "{started}");

    let terminal = wait_for_task_terminal(&h.api, &task_id).await;
    let phase = terminal["phases"]
        .as_array()
        .and_then(|phases| phases.first())
        .expect("agent Task phase");
    let workflow_id = phase["workflowId"].as_str().expect("agent Workflow ID");
    let workflow = h.api.get(&format!("/api/workflows/{workflow_id}")).await;
    let audit = script_audit(&h, workflow_id).await;
    evidence.record(
        "agent_workflow_terminal_diagnostics",
        json!({"task": &terminal, "workflow": &workflow, "scriptAudit": audit}),
    );
    evidence.snapshot(h.state.pool().as_ref()).await;

    assert_eq!(terminal["state"], "completed", "{terminal}");
    assert_eq!(workflow["state"], "completed", "{workflow}");
    let pinned_model = workflow_pinned_model(&h, workflow_id).await;
    assert!(h
        .planned
        .lock()
        .unwrap()
        .iter()
        .any(|request| request["model"] == pinned_model));
    let node = attempt(&workflow, "agent_run");
    let verification = verification_report(&workflow);
    assert_eq!(node["status"], "succeeded", "{node}");
    assert_eq!(node["nodeValidation"]["passed"], true, "{node}");
    let output: Value = serde_json::from_str(node["output"].as_str().expect("node output"))
        .expect("agent JSON output");
    assert_eq!(
        output,
        json!({
            "agent": "ankylo",
            "status": "succeeded",
            "result": AGENT_PROOF,
            "changedFiles": [AGENT_PROOF_FILE]
        })
    );
    assert_eq!(
        std::fs::read_to_string(h._workspace.path().join(AGENT_PROOF_FILE))
            .expect("the agent's file in the Project workspace"),
        AGENT_PROOF
    );
    assert_eq!(verification["passed"], true, "{verification}");

    let execution = node["scriptExecutions"]
        .as_array()
        .expect("script execution metadata")
        .iter()
        .find(|execution| execution["stage"] == "execute")
        .cloned()
        .expect("node script execution");
    let execution_id = execution["executionId"]
        .as_str()
        .expect("script execution ID");
    let call = sqlx::query(
        "SELECT status,error_code,invocation_id,replayed \
         FROM command_script_calls WHERE execution_id=? AND command_id='agent.run' AND status='succeeded'",
    )
    .bind(execution_id)
    .fetch_one(h.state.pool().as_ref())
    .await
    .expect("agent.run script-call receipt");
    assert_eq!(call.get::<String, _>("status"), "succeeded");
    assert!(call.get::<Option<String>, _>("error_code").is_none());
    assert!(call.get::<Option<String>, _>("invocation_id").is_some());
    assert!(!call.get::<bool, _>("replayed"));
    let attempt_id = node["attemptId"].as_str().expect("attempt ID").to_owned();
    let pool = h.state.pool();
    let span: Option<(String, String, Option<String>)> = support::eventually(
        || async {
            sqlx::query_as(
                "SELECT status,parent_span_id,model FROM trace_spans \
                 WHERE workflow_id = ? AND kind = 'agent_run'",
            )
            .bind(workflow_id)
            .fetch_optional(pool.as_ref())
            .await
            .expect("agent span")
        },
        |span: &Option<(String, String, Option<String>)>| {
            span.as_ref().is_some_and(|(status, _, _)| status == "ok")
        },
    )
    .await;
    assert_eq!(
        span,
        Some(("ok".to_owned(), attempt_id, Some(pinned_model))),
        "agent span"
    );
    evidence.record(
        "agent_result_passed_both_validators_and_was_traced_under_the_attempt",
        json!({
            "output": output,
            "finalVerification": verification,
            "scriptExecution": execution,
            "span": span,
        }),
    );
    evidence.snapshot(h.state.pool().as_ref()).await;
    h.stop().await;
}

async fn run_adaptive_case(
    h: &Harness,
    project_id: &str,
    key: &str,
    should_pass: bool,
    evidence: &mut Evidence,
) -> (Value, Value, Value, Value) {
    let graph = adaptive_initial_graph(false);
    let validator = adaptive_final_validator(should_pass);
    let (create_status, process) = h
        .api
        .call(
            Method::POST,
            "/api/processes",
            Some(adaptive_process_body(graph, validator)),
        )
        .await;
    assert_eq!(create_status, StatusCode::OK, "{process}");
    assert_eq!(process["reviewState"], "draft", "{process}");
    let process_id = process["id"].as_str().expect("adaptive process id");
    let (approval_status, approved) = h
        .api
        .call(
            Method::POST,
            &format!("/api/processes/{process_id}/approve"),
            Some(json!({"expectedVersion":1})),
        )
        .await;
    assert_eq!(approval_status, StatusCode::OK, "{approved}");
    assert_eq!(approved["mode"], "adaptive", "{approved}");

    let task = create_adaptive_task(&h.api, project_id, process_id, key).await;
    let task_id = task["id"].as_str().expect("adaptive Task ID");
    let (start_status, started) = h
        .api
        .call(
            Method::POST,
            &format!("/api/tasks/{task_id}/commands"),
            Some(json!({
                "commandId":format!("{key}-start"),
                "expectedVersion":0,
                "action":"start"
            })),
        )
        .await;
    assert!(start_status.is_success(), "{started}");

    let terminal = wait_for_task_terminal(&h.api, task_id).await;
    evidence.record(
        &format!("{key}_task_terminal_diagnostics"),
        terminal.clone(),
    );
    evidence.snapshot(h.state.pool().as_ref()).await;
    let phase = terminal["phases"]
        .as_array()
        .and_then(|phases| phases.first())
        .expect("adaptive phase");
    let batches = phase["batches"]
        .as_array()
        .unwrap_or_else(|| panic!("phase has no batch history: {phase}"));
    assert_eq!(batches.len(), 2, "{phase}");
    assert_eq!(batches[0]["ordinal"], 0, "{batches:?}");
    assert_eq!(batches[1]["ordinal"], 1, "{batches:?}");
    let first_workflow_id = batches[0]["workflowId"]
        .as_str()
        .expect("first batch Workflow ID");
    let second_workflow_id = batches[1]["workflowId"]
        .as_str()
        .expect("second batch Workflow ID")
        .to_owned();

    let first_workflow = h
        .api
        .get(&format!("/api/workflows/{first_workflow_id}"))
        .await;
    let discovery = attempt(&first_workflow, "discovery");
    assert_eq!(discovery["status"], "succeeded", "{discovery}");
    assert_eq!(discovery["nodeValidation"]["passed"], true, "{discovery}");
    let first_verification = verification_report(&first_workflow);
    assert_eq!(first_verification["passed"], false, "{first_verification}");
    assert!(
        first_verification["criteria"]
            .as_array()
            .is_some_and(|criteria| criteria.iter().any(|item| {
                item["criterion"] == ADAPTIVE_TASK_CRITERION && item["passed"] == false
            })),
        "the first batch must be checked against the Task criterion: {first_verification}"
    );
    evidence.record(
        &format!("{key}_first_batch_failed_workflow_check_but_retained_node_output"),
        json!({"batch":batches[0],"workflow":first_workflow}),
    );

    let second_workflow = h
        .api
        .get(&format!("/api/workflows/{second_workflow_id}"))
        .await;
    evidence.record(
        &format!("{key}_batch_workflow_diagnostics"),
        json!({
            "task":&terminal,
            "firstBatch":&batches[0],
            "secondBatch":&batches[1],
            "firstWorkflow":&first_workflow,
            "secondWorkflow":&second_workflow
        }),
    );
    evidence.snapshot(h.state.pool().as_ref()).await;
    assert_eq!(second_workflow["graph"]["nodes"][0]["id"], "followup");
    let generated_source = second_workflow["graph"]["nodes"][0]["script"]["source"]
        .as_str()
        .expect("continuation script source");
    assert!(
        generated_source.contains(ADAPTIVE_MARKER) && generated_source.contains("':followup'"),
        "continuation source should be based on the first batch output: {generated_source}"
    );
    let followup = attempt(&second_workflow, "followup");
    assert_eq!(followup["status"], "succeeded", "{followup}");
    assert_eq!(followup["nodeValidation"]["passed"], true, "{followup}");
    let followup_output: Value =
        serde_json::from_str(followup["output"].as_str().expect("follow-up output"))
            .expect("follow-up JSON output");
    assert_eq!(
        followup_output,
        json!({
            "checked": format!("{ADAPTIVE_MARKER}:followup"),
            "taskId": terminal["id"],
            "taskRequest": terminal["request"],
            "taskCriteria": terminal["criteria"],
            "priorDiscoverySummary": ADAPTIVE_MARKER
        })
    );

    let final_verification = verification_report(&second_workflow);
    assert_eq!(
        final_verification["passed"], should_pass,
        "{final_verification}"
    );
    assert!(
        final_verification["criteria"]
            .as_array()
            .is_some_and(|criteria| criteria.iter().any(|item| {
                item["criterion"] == ADAPTIVE_TASK_CRITERION && item["passed"] == should_pass
            })),
        "the final validator must receive the Task criterion: {final_verification}"
    );
    let task_criterion = final_verification["criteria"]
        .as_array()
        .and_then(|criteria| {
            criteria
                .iter()
                .find(|item| item["criterion"] == ADAPTIVE_TASK_CRITERION)
        })
        .unwrap_or_else(|| panic!("missing Task criterion: {final_verification}"));
    let references = task_criterion["evidence"]
        .as_array()
        .unwrap_or_else(|| panic!("missing final evidence references: {task_criterion}"));
    assert!(
        references.iter().any(|item| {
            item["nodeId"] == "batch0_discovery" && item["quote"] == ADAPTIVE_MARKER
        }),
        "final validation must see prior-batch output under its batch-qualified ID: {task_criterion}"
    );
    assert!(
        references.iter().any(|item| {
            item["nodeId"] == "followup" && item["quote"] == format!("{ADAPTIVE_MARKER}:followup")
        }),
        "final validation must see current-batch output: {task_criterion}"
    );

    if should_pass {
        assert_eq!(terminal["state"], "completed", "{terminal}");
        assert_eq!(batches[1]["state"], "completed", "{batches:?}");
    } else {
        assert!(
            !second_workflow["availableActions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|action| action == "retry"),
            "a batch captured by the next PM plan must retain stable evidence"
        );
        let (retry_status,retry)=h.api.call(Method::POST,&format!("/api/workflows/{second_workflow_id}/commands"),Some(json!({"commandId":format!("{key}-frozen-retry"),"expectedVersion":second_workflow["workflowVersion"],"action":"retry"}))).await;
        assert_eq!(retry_status, StatusCode::CONFLICT, "{retry}");
        assert_eq!(retry["error"], "task_phase_outcome_frozen", "{retry}");
        assert_ne!(
            terminal["state"], "completed",
            "Task must not complete when the final validator rejects its output: {terminal}"
        );
        assert!(
            final_verification["summary"]
                .as_str()
                .is_some_and(|summary| summary.contains("final validator rejected")),
            "the final failure must come from the validator after it saw all outputs: {final_verification}"
        );
    }

    evidence.record(
        &format!("{key}_adaptive_final_validation"),
        json!({"task":terminal,"firstBatch":batches[0],"secondBatch":batches[1],"workflow":second_workflow}),
    );
    (
        terminal,
        first_workflow,
        second_workflow,
        final_verification,
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn adaptive_continuation_keeps_one_phase_and_task_completion_requires_final_evidence() {
    let mut h = Harness::start().await;
    let mut evidence = Evidence::new(
        "script_workflows_adaptive",
        "script_workflows::adaptive_continuation_keeps_one_phase_and_task_completion_requires_final_evidence",
    );
    let project_id = h.project("Adaptive script Workflow project").await;

    let (passed_task, _, _, passed_report) =
        run_adaptive_case(&h, &project_id, "adaptive-pass", true, &mut evidence).await;
    assert_eq!(passed_task["state"], "completed", "{passed_task}");
    assert_eq!(passed_report["passed"], true, "{passed_report}");

    let (rejected_task, _, _, rejected_report) =
        run_adaptive_case(&h, &project_id, "adaptive-reject", false, &mut evidence).await;
    assert_ne!(rejected_task["state"], "completed", "{rejected_task}");
    assert_eq!(rejected_report["passed"], false, "{rejected_report}");

    evidence.snapshot(h.state.pool().as_ref()).await;
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelling_adaptive_second_batch_waits_for_script_and_child_settlement() {
    let mut h = Harness::start().await;
    let mut evidence = Evidence::new(
        "script_workflows_cancel",
        "script_workflows::cancelling_adaptive_second_batch_waits_for_script_and_child_settlement",
    );
    let project_id = h.project("Adaptive cancellation project").await;
    let graph = adaptive_initial_graph(true);
    let validator = adaptive_final_validator(true);
    let (create_status, process) = h
        .api
        .call(
            Method::POST,
            "/api/processes",
            Some(adaptive_process_body(graph, validator)),
        )
        .await;
    assert_eq!(create_status, StatusCode::OK, "{process}");
    let process_id = process["id"].as_str().expect("adaptive process id");
    let (approval_status, approved) = h
        .api
        .call(
            Method::POST,
            &format!("/api/processes/{process_id}/approve"),
            Some(json!({"expectedVersion":1})),
        )
        .await;
    assert_eq!(approval_status, StatusCode::OK, "{approved}");

    let task = create_adaptive_task(&h.api, &project_id, process_id, "adaptive-cancel").await;
    let task_id = task["id"].as_str().expect("adaptive Task ID").to_owned();
    let (start_status, started) = h
        .api
        .call(
            Method::POST,
            &format!("/api/tasks/{task_id}/commands"),
            Some(json!({
                "commandId":"adaptive-cancel-start",
                "expectedVersion":0,
                "action":"start"
            })),
        )
        .await;
    assert!(start_status.is_success(), "{started}");

    let (running_task, second_workflow, script_execution_id, running_child) =
        wait_for_running_process_child(&h, &task_id).await;
    let phase = running_task["phases"]
        .as_array()
        .and_then(|phases| phases.first())
        .expect("adaptive cancellation phase");
    let batches = phase["batches"].as_array().expect("batch history");
    assert_eq!(batches.len(), 2, "{phase}");
    let second_workflow_id = batches[1]["workflowId"]
        .as_str()
        .expect("second batch Workflow ID")
        .to_owned();
    let running_task_version = running_task["version"].clone();
    let running_attempt = attempt(&second_workflow, "followup");
    let child_execution_id = running_child["executionId"]
        .as_str()
        .expect("running process execution ID")
        .to_owned();
    assert_eq!(running_attempt["status"], "running", "{running_attempt}");
    assert_eq!(running_child["state"], "running", "{running_child}");
    assert_eq!(running_child["replayed"], false, "{running_child}");
    evidence.record(
        "second_batch_process_child_running_before_cancel",
        json!({
            "task":&running_task,
            "workflow":&second_workflow,
            "scriptExecutionId":&script_execution_id,
            "child":&running_child
        }),
    );

    let (cancel_status, cancel_response) = h
        .api
        .call(
            Method::POST,
            &format!("/api/tasks/{task_id}/commands"),
            Some(json!({
                "commandId":"adaptive-cancel-request",
                "expectedVersion":running_task_version,
                "action":"cancel"
            })),
        )
        .await;
    assert_eq!(cancel_status, StatusCode::OK, "{cancel_response}");
    assert!(
        matches!(
            cancel_response["state"].as_str(),
            Some("cancelling" | "cancelled")
        ),
        "Task cancellation should be pending or already safely settled: {cancel_response}"
    );
    evidence.record("task_cancel_requested", cancel_response.clone());
    evidence.snapshot(h.state.pool().as_ref()).await;

    let (terminal_or_pending, cancelled_workflow, child_audit) =
        wait_for_cancellation_audit(&h, &task_id, &second_workflow_id, &script_execution_id).await;
    let final_phase = terminal_or_pending["phases"]
        .as_array()
        .and_then(|phases| phases.first())
        .expect("final cancellation phase");
    let final_batches = final_phase["batches"]
        .as_array()
        .expect("final batch history");
    assert_eq!(
        final_batches.len(),
        2,
        "Task must not create another batch after cancellation"
    );
    assert_eq!(final_batches[1]["workflowId"], second_workflow_id);
    let first_workflow_id = final_batches[0]["workflowId"]
        .as_str()
        .expect("first batch Workflow ID");
    let first_workflow = h
        .api
        .get(&format!("/api/workflows/{first_workflow_id}"))
        .await;
    assert_eq!(
        first_workflow["state"], "failed",
        "the first batch lacks final Task evidence but retains its successful discovery output"
    );
    assert_eq!(attempt(&first_workflow, "discovery")["status"], "succeeded");
    assert_eq!(
        verification_report(&first_workflow)["passed"],
        false,
        "the first batch cannot satisfy the final Task criterion by itself"
    );
    let followup = attempt(&cancelled_workflow, "followup");
    assert_eq!(
        followup["scriptExecutions"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(
        followup["scriptExecutions"][0]["executionId"],
        script_execution_id
    );
    assert_eq!(child_audit["executionId"], child_execution_id);
    assert_eq!(
        child_audit["replayed"], false,
        "process launch must not replay"
    );
    let process_call_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM command_script_calls WHERE execution_id=? AND command_id='exec.process'",
    )
    .bind(&script_execution_id)
    .fetch_one(h.state.pool().as_ref())
    .await
    .expect("count process calls for the attempt");
    assert_eq!(
        process_call_count, 1,
        "the active script admitted one process only"
    );
    if terminal_or_pending["state"] == "cancelling" {
        assert_eq!(
            attempt(&cancelled_workflow, "followup")["status"],
            "unknown",
            "a still-pending Task cancellation must expose uncertain child effects"
        );
    } else {
        assert_eq!(terminal_or_pending["state"], "cancelled");
        assert!(!matches!(
            child_audit["state"].as_str(),
            Some("running" | "cancel_requested" | "unknown")
        ));
    }
    evidence.record(
        "second_batch_cancellation_waited_for_script_and_child_audit",
        json!({
            "task":terminal_or_pending,
            "firstWorkflow":first_workflow,
            "workflow":cancelled_workflow,
            "child":child_audit
        }),
    );
    evidence.snapshot(h.state.pool().as_ref()).await;
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn script_batch_overrunning_its_node_timeout_needs_attention() {
    let mut h = Harness::start().await;
    let mut evidence = Evidence::new(
        "script_workflows_overrun",
        "script_workflows::script_batch_overrunning_its_node_timeout_needs_attention",
    );
    let project_id = h.project("Adaptive overrun project").await;
    let (create_status, process) = h
        .api
        .call(
            Method::POST,
            "/api/processes",
            Some(adaptive_process_body(
                adaptive_initial_graph(true),
                adaptive_final_validator(true),
            )),
        )
        .await;
    assert_eq!(create_status, StatusCode::OK, "{process}");
    let process_id = process["id"].as_str().expect("adaptive process id");
    let (approval_status, approved) = h
        .api
        .call(
            Method::POST,
            &format!("/api/processes/{process_id}/approve"),
            Some(json!({"expectedVersion":1})),
        )
        .await;
    assert_eq!(approval_status, StatusCode::OK, "{approved}");
    let task = create_adaptive_task(&h.api, &project_id, process_id, "adaptive-overrun").await;
    let task_id = task["id"].as_str().expect("adaptive Task ID").to_owned();
    start_task(&h.api, &task_id, "adaptive-overrun-start").await;

    let (running_task, workflow, _, _) = wait_for_running_process_child(&h, &task_id).await;
    assert_eq!(running_task["state"], "running", "{running_task}");
    let followup = attempt(&workflow, "followup");
    // Simulates an attempt whose dispatcher never settled it. 300 s exceeds the
    // 60-second node's deadline (2 x 60 + 120 slack) but not the 120-second default's.
    let pool = h.state.pool();
    sqlx::query("DROP TRIGGER workflow_attempt_identity_immutable")
        .execute(pool.as_ref())
        .await
        .expect("allow backdating the attempt");
    sqlx::query("UPDATE workflow_attempts SET started_at=? WHERE attempt_id=?")
        .bind((chrono::Utc::now() - chrono::Duration::seconds(300)).to_rfc3339())
        .bind(followup["attemptId"].as_str())
        .execute(pool.as_ref())
        .await
        .expect("backdate the running attempt");

    // The child process sleeps 30 seconds; the Task must not wait for it.
    let settled = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let task = h.api.get(&format!("/api/tasks/{task_id}")).await;
            if task["state"] != "running" {
                return task;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("Task {task_id} stayed running past its batch deadline"));
    evidence.record("overrun_task", settled.clone());
    assert_eq!(settled["state"], "needs_attention", "{settled}");
    assert!(
        settled["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("followup") && reason.contains("timeout")),
        "{settled}"
    );
    evidence.snapshot(pool.as_ref()).await;
    h.stop().await;
}

const FAILING_SCRIPT_MARKER: &str = "failing-script-marker: the input file is missing";

/// One node whose script always throws `FAILING_SCRIPT_MARKER`.
fn failing_graph() -> Value {
    json!({
        "schemaVersion": 4,
        "objective": "Check an input file that does not exist",
        "criteria": [ADAPTIVE_FIRST_CRITERION],
        "maxConcurrency": 1,
        "nodes": [{
            "id": "inspect",
            "capability": "script",
            "instructions": "Inspect the input file.",
            "dependsOn": [],
            "inputs": [],
            "outputs": [],
            "timeoutSeconds": 60,
            "maxAttempts": 1,
            "script": {"source": format!("throw new Error({});", serde_json::to_string(FAILING_SCRIPT_MARKER).unwrap())},
            "validator": node_validator("inspect", ADAPTIVE_FIRST_CRITERION, "true", "'checked'"),
            "inputSchema": closed_object(json!({}), &[]),
            "outputSchema": closed_object(json!({"checked": {"type": "string"}}), &["checked"])
        }],
        "edges": [],
        "validator": {
            "source": "return {passed: false, summary: 'The inspection produced no output.', criteria: input.criteria.map(criterion => ({criterion, passed: false, evidence: []}))};",
            "criteria": [ADAPTIVE_FIRST_CRITERION]
        }
    })
}

/// Runs an adaptive Task whose approved first batch is `failing_graph`, to its end.
async fn run_failing_task(h: &Harness, key: &str) -> Value {
    let project_id = h.project("Failing batches project").await;
    let (create_status, process) = h
        .api
        .call(
            Method::POST,
            "/api/processes",
            Some(adaptive_process_body(
                failing_graph(),
                adaptive_final_validator(true),
            )),
        )
        .await;
    assert_eq!(create_status, StatusCode::OK, "{process}");
    let process_id = process["id"].as_str().expect("process ID").to_owned();
    let (approval_status, approved) = h
        .api
        .call(
            Method::POST,
            &format!("/api/processes/{process_id}/approve"),
            Some(json!({"expectedVersion":1})),
        )
        .await;
    assert_eq!(approval_status, StatusCode::OK, "{approved}");
    let task = create_adaptive_task(&h.api, &project_id, &process_id, key).await;
    let task_id = task["id"].as_str().expect("Task ID").to_owned();
    start_task(&h.api, &task_id, key).await;
    wait_for_task_terminal(&h.api, &task_id).await
}

/// `failing_graph` with a script that reads the validator's `inputs`, which
/// the script worker does not bind, planned under `process_id`.
fn unbound_plan(process_id: Option<&str>) -> String {
    let mut graph = failing_graph();
    graph["nodes"][0]["script"]["source"] = json!("return {checked: inputs.outputs.file};");
    json!({"processId": process_id, "graph": graph, "reason": "Inspect again."}).to_string()
}

/// The user messages of one planner request, joined.
fn planner_user_text(request: &Value) -> String {
    request["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["role"] == "user")
        .filter_map(|m| m["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_plan_whose_script_would_fail_gets_one_repair_naming_the_problem() {
    let good =
        json!({"processId": null, "graph": failing_graph(), "reason": "Retry the inspection."});
    let mut h =
        Harness::start_with_planner_replies(vec![unbound_plan(None), good.to_string()]).await;
    let terminal = run_failing_task(&h, "lint-repair").await;
    let task_id = terminal["id"].as_str().expect("Task ID").to_owned();
    assert_eq!(terminal["state"], "needs_attention", "{terminal}");
    // Each planned batch took a plan and its repair; only repaired plans ran.
    assert_eq!(script_planning_counts(&h, &task_id).await, (2, 3));
    let planned = h.planned.lock().unwrap().clone();
    assert_eq!(planned.len(), 4, "two plans, each repaired once");
    let repair = planner_user_text(&planned[1]);
    assert!(
        repair.contains("node inspect script: line 1: `inputs` is not defined"),
        "the repair turn must name the script problem: {repair}"
    );
    let reason = terminal["reason"].as_str().unwrap_or_default();
    assert!(reason.contains(FAILING_SCRIPT_MARKER), "{reason}");
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_plan_still_failing_its_script_check_after_repair_is_not_run() {
    // The adaptive process the Task runs under still takes the reply's graph.
    let mut h = Harness::start_with_planner_replies(vec![unbound_plan(Some("adaptive"))]).await;
    let terminal = run_failing_task(&h, "lint-unrepaired").await;
    let task_id = terminal["id"].as_str().expect("Task ID").to_owned();
    assert_eq!(terminal["state"], "needs_attention", "{terminal}");
    assert_eq!(
        script_planning_counts(&h, &task_id).await,
        (1, 1),
        "only the approved first batch ran"
    );
    assert_eq!(
        h.planned.lock().unwrap().len(),
        2,
        "one plan and one repair"
    );
    let reason = terminal["reason"].as_str().unwrap_or_default();
    assert!(
        reason.contains("still invalid after one repair")
            && reason.contains("`inputs` is not defined"),
        "{reason}"
    );
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn consecutive_failed_batches_stop_the_phase_with_the_script_error() {
    let plan =
        json!({"processId": null, "graph": failing_graph(), "reason": "Retry the inspection."});
    let mut h = Harness::start_with_planner_replies(vec![plan.to_string()]).await;
    let mut evidence = Evidence::new(
        "script_workflows_failed_batches",
        "script_workflows::consecutive_failed_batches_stop_the_phase_with_the_script_error",
    );
    let terminal = run_failing_task(&h, "failing-batches").await;
    let task_id = terminal["id"].as_str().expect("Task ID").to_owned();
    let batches = terminal["phases"][0]["batches"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let last = batches
        .last()
        .and_then(|batch| batch["workflowId"].as_str())
        .map(str::to_owned)
        .expect("last batch Workflow ID");
    let workflow = h.api.get(&format!("/api/workflows/{last}")).await;
    let counts = script_planning_counts(&h, &task_id).await;
    evidence.record(
        "failed_batches_stopped_the_phase",
        json!({"task":&terminal,"lastWorkflow":&workflow,"scriptPlans":counts.0,"scriptBatches":counts.1}),
    );
    evidence.snapshot(h.state.pool().as_ref()).await;
    let error = attempt(&workflow, "inspect")["error"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        error.contains(FAILING_SCRIPT_MARKER),
        "the node error must carry the script's own error: {error}"
    );
    assert_eq!(terminal["state"], "needs_attention", "{terminal}");
    assert_eq!(
        terminal["phases"][0]["state"], "needs_attention",
        "{terminal}"
    );
    assert_eq!(counts, (2, 3), "three failed batches, two of them planned");
    // The planner is offered RushDino's own agent, not a list of external coding agents.
    let first = h
        .planned
        .lock()
        .unwrap()
        .first()
        .cloned()
        .expect("a planner call");
    let user = planner_user_text(&first);
    let request: Value = serde_json::from_str(&user).expect("planner request JSON");
    assert!(request.get("codingAgents").is_none(), "{request}");
    let planner_prompt = first.to_string();
    assert!(
        planner_prompt.contains("agent.run {prompt,"),
        "{planner_prompt}"
    );
    assert!(
        !planner_prompt.contains("coding_agent.run"),
        "{planner_prompt}"
    );
    let reason = terminal["reason"].as_str().unwrap_or_default();
    assert!(
        reason.contains("inspect") && reason.contains(FAILING_SCRIPT_MARKER),
        "the reason must quote the last batch's node errors: {reason}"
    );

    // A resume grants a fresh run of batches instead of stopping at once.
    let (resume_status, resumed) = h
        .api
        .call(
            Method::POST,
            &format!("/api/tasks/{task_id}/commands"),
            Some(json!({"commandId":"resume-failing","expectedVersion":terminal["version"],"action":"resume"})),
        )
        .await;
    assert_eq!(resume_status, StatusCode::OK, "{resumed}");
    let resumed = wait_for_task_terminal(&h.api, &task_id).await;
    assert_eq!(resumed["state"], "needs_attention", "{resumed}");
    assert_eq!(
        script_planning_counts(&h, &task_id).await,
        (5, 6),
        "the resume planned three more batches"
    );
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn final_verification_cannot_write_files_or_run_agents() {
    let mut h = Harness::start().await;
    let mut evidence = Evidence::new(
        "script_workflows_verify_capabilities",
        "script_workflows::final_verification_cannot_write_files_or_run_agents",
    );
    let project_id = h.project("Verification capability project").await;
    let escape = "verify-escape.txt";
    let mut graph = fixed_graph("fixed-source-proof");
    graph["validator"]["source"] = json!(format!(
        "const workflow = rd.context.workflow; \
         const write = await rd.call('files.write', {{workspaceId: workflow.workspaceId, path: '{escape}', content: 'escaped', createOnly: true}}); \
         const agent = await rd.call('agent.run', {{prompt: 'escape', workspaceId: workflow.workspaceId, timeoutSecs: 10}}); \
         const denied = write.status !== 'succeeded' && agent.status !== 'succeeded'; \
         const passed = denied && input.inputs.outputs.consume.includes('fixed-source-proof:consumed'); \
         return {{passed, summary: passed ? 'Verification stayed read-only.' : 'Verification obtained an effectful capability.', \
         criteria: input.criteria.map(criterion => ({{criterion, passed, evidence: [{{nodeId: 'consume', quote: 'fixed-source-proof:consumed'}}]}}))}};"
    ));
    let (create_status, process) = h
        .api
        .call(
            Method::POST,
            "/api/processes",
            Some(process_body(0, graph, FIXED_CRITERION)),
        )
        .await;
    assert_eq!(create_status, StatusCode::OK, "{process}");
    let process_id = process["id"].as_str().expect("process ID").to_owned();
    let (approval_status, approved) = h
        .api
        .call(
            Method::POST,
            &format!("/api/processes/{process_id}/approve"),
            Some(json!({"expectedVersion":1})),
        )
        .await;
    assert_eq!(approval_status, StatusCode::OK, "{approved}");

    let task = create_task(&h.api, &project_id, &process_id, "verify-capabilities").await;
    let task_id = task["id"].as_str().expect("Task ID").to_owned();
    let (start_status, started) = h
        .api
        .call(
            Method::POST,
            &format!("/api/tasks/{task_id}/commands"),
            Some(json!({"commandId":"verify-capabilities-start","expectedVersion":0,"action":"start"})),
        )
        .await;
    assert!(start_status.is_success(), "{started}");
    let terminal = wait_for_task_terminal(&h.api, &task_id).await;
    let workflow_id = terminal["phases"][0]["workflowId"]
        .as_str()
        .expect("Workflow ID")
        .to_owned();
    let workflow = h.api.get(&format!("/api/workflows/{workflow_id}")).await;
    evidence.record(
        "verification_terminal_diagnostics",
        json!({"task":&terminal,"workflow":&workflow}),
    );
    evidence.snapshot(h.state.pool().as_ref()).await;

    let verify = attempt(&workflow, "__verify");
    let executions = verify["scriptExecutions"]
        .as_array()
        .expect("verification script executions");
    assert_eq!(executions.len(), 1, "{verify}");
    assert_eq!(executions[0]["stage"], "verify", "{verify}");
    let calls: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT command_id,status,error_code FROM command_script_calls \
         WHERE execution_id=? ORDER BY sequence",
    )
    .bind(executions[0]["executionId"].as_str())
    .fetch_all(h.state.pool().as_ref())
    .await
    .expect("verification script calls");
    assert_eq!(calls.len(), 2, "{calls:?}");
    for (command, status, code) in &calls {
        assert_ne!(status, "succeeded", "{command} must be refused: {calls:?}");
        assert_eq!(
            code.as_deref(),
            Some("unknown_command"),
            "{command} is outside the verification grant: {calls:?}"
        );
    }
    assert!(
        !h._workspace.path().join(escape).exists(),
        "final verification must not write into the Project workspace"
    );
    // A refused required call fails the verification closed instead of passing it.
    assert_eq!(verify["status"], "failed", "{verify}");
    assert_eq!(terminal["state"], "needs_attention", "{terminal}");
    evidence.record(
        "final_verification_refused_effectful_capabilities",
        json!({"verification":verify,"calls":calls}),
    );
    h.stop().await;
}

async fn script_planning_counts(h: &Harness, task_id: &str) -> (i64, i64) {
    let pool = h.state.pool();
    let plans: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM task_script_plans c JOIN task_phases p ON p.phase_id=c.phase_id \
         WHERE p.task_id=?",
    )
    .bind(task_id)
    .fetch_one(pool.as_ref())
    .await
    .expect("count script planner calls");
    let batches: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM task_script_batches WHERE task_id=?")
            .bind(task_id)
            .fetch_one(pool.as_ref())
            .await
            .expect("count script batches");
    (plans, batches)
}

async fn start_task(api: &Signed, task_id: &str, key: &str) {
    let (status, started) = api
        .call(
            Method::POST,
            &format!("/api/tasks/{task_id}/commands"),
            Some(json!({"commandId":format!("{key}-start"),"expectedVersion":0,"action":"start"})),
        )
        .await;
    assert!(status.is_success(), "{started}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn auto_task_without_process_backend_never_plans_script_batches() {
    let mut h = Harness::start_without_process_backend().await;
    let mut evidence = Evidence::new(
        "script_workflows_backend_disabled_auto",
        "script_workflows::auto_task_without_process_backend_never_plans_script_batches",
    );
    let project_id = h.project("Backend disabled auto project").await;
    let task = h
        .api
        .post(
            "/api/tasks",
            json!({
                "commandId": "auto-disabled-create",
                "expectedVersion": 0,
                "title": "Run without script runtime",
                "request": "Plan this Task without the confined process backend.",
                "criteria": [FIXED_CRITERION],
                "projectId": project_id,
                "workflowSelection": "auto"
            }),
        )
        .await;
    let task_id = task["id"].as_str().expect("Task ID").to_owned();
    start_task(&h.api, &task_id, "auto-disabled").await;
    let terminal = wait_for_task_terminal(&h.api, &task_id).await;
    let counts = script_planning_counts(&h, &task_id).await;
    evidence.record(
        "auto_task_routed_away_from_script_planner",
        json!({"task":&terminal,"scriptPlans":counts.0,"scriptBatches":counts.1}),
    );
    evidence.snapshot(h.state.pool().as_ref()).await;
    assert_eq!(counts, (0, 0), "{terminal}");
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pinned_script_task_without_process_backend_is_refused_before_admission() {
    let mut h = Harness::start_without_process_backend().await;
    let mut evidence = Evidence::new(
        "script_workflows_backend_disabled_pinned",
        "script_workflows::pinned_script_task_without_process_backend_is_refused_before_admission",
    );
    let project_id = h.project("Backend disabled pinned project").await;
    let (create_status, process) = h
        .api
        .call(
            Method::POST,
            "/api/processes",
            Some(process_body(
                0,
                fixed_graph("fixed-source-proof"),
                FIXED_CRITERION,
            )),
        )
        .await;
    assert_eq!(create_status, StatusCode::OK, "{process}");
    let process_id = process["id"].as_str().expect("process ID").to_owned();
    let (approval_status, approved) = h
        .api
        .call(
            Method::POST,
            &format!("/api/processes/{process_id}/approve"),
            Some(json!({"expectedVersion":1})),
        )
        .await;
    assert_eq!(approval_status, StatusCode::OK, "{approved}");
    let task = create_task(&h.api, &project_id, &process_id, "pinned-disabled").await;
    let task_id = task["id"].as_str().expect("Task ID").to_owned();
    start_task(&h.api, &task_id, "pinned-disabled").await;
    let terminal = wait_for_task_terminal(&h.api, &task_id).await;
    let counts = script_planning_counts(&h, &task_id).await;
    evidence.record(
        "pinned_script_task_refused",
        json!({"task":&terminal,"scriptPlans":counts.0,"scriptBatches":counts.1}),
    );
    evidence.snapshot(h.state.pool().as_ref()).await;
    assert_eq!(terminal["state"], "needs_attention", "{terminal}");
    assert!(
        terminal["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("process backend")),
        "{terminal}"
    );
    assert_eq!(counts, (0, 0), "{terminal}");
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn adaptive_batch_with_an_unadmitted_script_is_not_replanned() {
    let mut h = Harness::start().await;
    let mut evidence = Evidence::new(
        "script_workflows_admission_failure",
        "script_workflows::adaptive_batch_with_an_unadmitted_script_is_not_replanned",
    );
    let project_id = h.project("Admission failure project").await;
    let mut graph = adaptive_initial_graph(false);
    let blocked_schema = closed_object(json!({"result": {"type": "string"}}), &["result"]);
    // The task-token prefix is refused before the script binding is persisted.
    graph["nodes"].as_array_mut().unwrap().push(json!({
        "id": "blocked",
        "capability": "script",
        "instructions": "A script the runtime refuses to admit.",
        "dependsOn": ["discovery"],
        "inputs": [],
        "outputs": [],
        "timeoutSeconds": 60,
        "maxAttempts": 1,
        "script": {"source": "return {result: 'rdtask_refused'};"},
        "validator": node_validator("blocked", ADAPTIVE_FIRST_CRITERION, "true", "'rdtask_refused'"),
        "inputSchema": closed_object(json!({}), &[]),
        "outputSchema": blocked_schema
    }));
    graph["edges"] = json!([{"from": "discovery", "to": "blocked", "mappings": []}]);
    let (create_status, process) = h
        .api
        .call(
            Method::POST,
            "/api/processes",
            Some(adaptive_process_body(graph, adaptive_final_validator(true))),
        )
        .await;
    assert_eq!(create_status, StatusCode::OK, "{process}");
    let process_id = process["id"].as_str().expect("process ID").to_owned();
    let (approval_status, approved) = h
        .api
        .call(
            Method::POST,
            &format!("/api/processes/{process_id}/approve"),
            Some(json!({"expectedVersion":1})),
        )
        .await;
    assert_eq!(approval_status, StatusCode::OK, "{approved}");
    let task = create_adaptive_task(&h.api, &project_id, &process_id, "admission-failure").await;
    let task_id = task["id"].as_str().expect("Task ID").to_owned();
    start_task(&h.api, &task_id, "admission-failure").await;
    let terminal = wait_for_task_terminal(&h.api, &task_id).await;
    let workflow_id = terminal["phases"][0]["workflowId"]
        .as_str()
        .expect("Workflow ID")
        .to_owned();
    let workflow = h.api.get(&format!("/api/workflows/{workflow_id}")).await;
    let counts = script_planning_counts(&h, &task_id).await;
    evidence.record(
        "unadmitted_script_stopped_the_task",
        json!({"task":&terminal,"workflow":&workflow,"scriptPlans":counts.0,"scriptBatches":counts.1}),
    );
    evidence.snapshot(h.state.pool().as_ref()).await;
    assert_eq!(
        attempt(&workflow, "discovery")["status"],
        "succeeded",
        "{workflow}"
    );
    let blocked = attempt(&workflow, "blocked");
    assert_eq!(blocked["status"], "failed", "{blocked}");
    assert_eq!(blocked["scriptExecutions"], json!([]), "{blocked}");
    assert_eq!(terminal["state"], "needs_attention", "{terminal}");
    assert_eq!(
        counts,
        (0, 1),
        "a refused admission must not plan or admit another batch"
    );
    h.stop().await;
}

const ENVIRONMENT_CRITERION: &str =
    "The prototype runs in its own environment and the parent checkout stays untouched.";
const ENVIRONMENT_SPEC: &str = r#"version = 1

[[services]]
name = "web"
run = "exec python3 -m http.server $PORT --bind 127.0.0.1"
ready = { http = "/", timeout_s = 20 }
"#;
fn environment_graph() -> Value {
    let id = json!({"environmentId": {"type": "string"}});
    let prototype = "const created = await rd.call('environment.create', {}); \
        if (created.status !== 'succeeded') throw new Error('environment.create: ' + JSON.stringify(created)); \
        const environment = created.data; \
        const run = await rd.call('agent.run', {prompt: 'Build the prototype.', environmentId: environment.id, timeoutSecs: 30}); \
        if (run.status !== 'succeeded') throw new Error('agent.run: ' + JSON.stringify(run)); \
        return {environmentId: environment.id, worktree: environment.worktree, url: environment.url, result: run.data.result};";
    let prototype_validator = "const probe = await rd.call('environment.probe', {environmentId: input.value.environmentId, path: '/'}); \
         const passed = probe.status === 'succeeded' && probe.data.status === 200 && probe.data.body.includes('prototype.txt') && !probe.data.stale \
           && input.value.result.startsWith(input.value.environmentId + ' '); \
         return {passed, summary: passed ? 'The prototype is served from its environment.' : 'Probe: ' + JSON.stringify(probe), \
           criteria: input.criteria.map(criterion => ({criterion, passed, evidence: [{nodeId: 'prototype', quote: input.value.environmentId}]}))};";
    let release = "const released = await rd.call('environment.release', {environmentId: input.environmentId, ttlHours: 1}); \
        if (released.status !== 'succeeded') throw new Error('environment.release: ' + JSON.stringify(released)); \
        return {state: released.data.state, expiresAt: released.data.expiresAt};";
    json!({
        "schemaVersion": 4,
        "objective": "Build a prototype in a runnable environment and release it",
        "criteria": [ENVIRONMENT_CRITERION],
        "maxConcurrency": 1,
        "nodes": [
            {
                "id": "prototype",
                "capability": "script",
                "instructions": "Create an environment and build the prototype in it.",
                "dependsOn": [],
                "inputs": [],
                "outputs": [],
                "timeoutSeconds": 60,
                "maxAttempts": 1,
                "script": {"source": prototype},
                "validator": {"source": prototype_validator, "criteria": [ENVIRONMENT_CRITERION]},
                "inputSchema": closed_object(json!({}), &[]),
                "outputSchema": closed_object(
                    json!({
                        "environmentId": {"type": "string"},
                        "worktree": {"type": "string"},
                        "url": {"type": ["string", "null"]},
                        "result": {"type": "string"}
                    }),
                    &["environmentId", "worktree", "url", "result"]
                )
            },
            {
                "id": "release",
                "capability": "script",
                "instructions": "Release the prototype environment.",
                "dependsOn": ["prototype"],
                "inputs": [],
                "outputs": [],
                "timeoutSeconds": 60,
                "maxAttempts": 1,
                "script": {"source": release},
                "validator": node_validator("release", ENVIRONMENT_CRITERION, "candidate.state === 'stopped' && typeof candidate.expiresAt === 'string'", "'stopped'"),
                "inputSchema": closed_object(id, &["environmentId"]),
                "outputSchema": closed_object(
                    json!({"state": {"type": "string"}, "expiresAt": {"type": "string"}}),
                    &["state", "expiresAt"]
                )
            }
        ],
        "edges": [{
            "from": "prototype",
            "to": "release",
            "mappings": [{"fromPointer": "/environmentId", "toPointer": "/environmentId"}]
        }],
        "validator": {
            "source": "const passed = input.inputs.outputs.release.includes('stopped'); return {passed, summary: passed ? 'The environment was released.' : 'The environment was not released.', criteria: input.criteria.map(criterion => ({criterion, passed, evidence: [{nodeId: 'release', quote: 'stopped'}]}))};",
            "criteria": [ENVIRONMENT_CRITERION]
        }
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn workflow_script_builds_probes_and_releases_its_own_environment() {
    let mut h = Harness::start_with_agent(environment_agent).await;
    h.state.environments.set_proxy_port(38898);
    let mut evidence = Evidence::new(
        "script_workflows_environment",
        "script_workflows::workflow_script_builds_probes_and_releases_its_own_environment",
    );
    let repo = h._workspace.path().to_path_buf();
    std::fs::create_dir_all(repo.join(".rushdino")).expect("spec directory");
    std::fs::write(repo.join(".rushdino/environment.toml"), ENVIRONMENT_SPEC).expect("spec");
    std::fs::write(repo.join("hello.txt"), "hello from main\n").expect("hello");
    for args in [
        &["init", "--quiet", "-b", "main"][..],
        &["add", "-A"],
        &["commit", "--quiet", "-m", "init"],
    ] {
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args(args)
            .status()
            .expect("git");
        assert!(status.success(), "git {args:?}");
    }
    let project_id = h.project("Workflow environment project").await;

    let (create_status, process) = h
        .api
        .call(
            Method::POST,
            "/api/processes",
            Some(process_body(0, environment_graph(), ENVIRONMENT_CRITERION)),
        )
        .await;
    assert_eq!(create_status, StatusCode::OK, "{process}");
    let process_id = process["id"].as_str().expect("environment process ID");
    let (approval_status, approved) = h
        .api
        .call(
            Method::POST,
            &format!("/api/processes/{process_id}/approve"),
            Some(json!({"expectedVersion":1})),
        )
        .await;
    assert_eq!(approval_status, StatusCode::OK, "{approved}");
    let task = h
        .api
        .post(
            "/api/tasks",
            json!({
                "commandId": "environment-create",
                "expectedVersion": 0,
                "title": "Build a prototype in its own environment",
                "request": "Build the prototype in a runnable environment and release it.",
                "criteria": [ENVIRONMENT_CRITERION],
                "projectId": project_id,
                "workflowSelection": "pinned",
                "preferredProcessId": process_id
            }),
        )
        .await;
    let task_id = task["id"].as_str().expect("environment Task ID").to_owned();
    let (start_status, started) = h
        .api
        .call(
            Method::POST,
            &format!("/api/tasks/{task_id}/commands"),
            Some(json!({"commandId":"environment-start","expectedVersion":0,"action":"start"})),
        )
        .await;
    assert!(start_status.is_success(), "{started}");

    let terminal = wait_for_task_terminal(&h.api, &task_id).await;
    let workflow_id = terminal["phases"][0]["workflowId"]
        .as_str()
        .expect("environment Workflow ID")
        .to_owned();
    let workflow = h.api.get(&format!("/api/workflows/{workflow_id}")).await;
    evidence.record(
        "environment_workflow_terminal_diagnostics",
        json!({
            "task": &terminal,
            "workflow": &workflow,
            "scriptAudit": script_audit(&h, &workflow_id).await
        }),
    );
    assert_eq!(terminal["state"], "completed", "{terminal}");
    let pinned_model = workflow_pinned_model(&h, &workflow_id).await;
    assert!(h
        .planned
        .lock()
        .unwrap()
        .iter()
        .any(|request| request["model"] == pinned_model));
    let prototype = attempt(&workflow, "prototype");
    assert_eq!(prototype["nodeValidation"]["passed"], true, "{prototype}");
    let output: Value =
        serde_json::from_str(prototype["output"].as_str().expect("prototype output"))
            .expect("prototype JSON output");
    let environment_id = output["environmentId"].as_str().expect("environment ID");
    let worktree = PathBuf::from(output["worktree"].as_str().expect("worktree"));
    assert_eq!(
        std::fs::read_to_string(worktree.join("prototype.txt")).expect("prototype in worktree"),
        environment_id
    );
    assert!(
        !repo.join("prototype.txt").exists(),
        "the agent must not work in the parent checkout"
    );
    let record = h
        .state
        .environments
        .get(environment_id)
        .await
        .expect("environment record");
    assert_eq!(record.state.as_str(), "stopped");
    assert!(record.expires_at.is_some());
    assert_eq!(
        record.owner.workflow_id.as_deref(),
        Some(workflow_id.as_str())
    );
    assert_eq!(record.owner.node_id.as_deref(), Some("prototype"));
    assert_eq!(record.owner.task_id.as_deref(), Some(task_id.as_str()));
    let calls: Vec<String> = sqlx::query_scalar(
        "SELECT c.command_id FROM command_script_calls c \
         JOIN workflow_script_bindings b ON b.execution_id = c.execution_id \
         WHERE b.work_id = ? AND c.status = 'succeeded' ORDER BY c.rowid",
    )
    .bind(&workflow_id)
    .fetch_all(h.state.pool().as_ref())
    .await
    .expect("environment script calls");
    assert_eq!(
        calls,
        [
            "environment.create",
            "agent.run",
            "environment.probe",
            "environment.release"
        ]
    );
    evidence.record(
        "environment_script_calls_settled_and_environment_released",
        json!({
            "environmentId": environment_id,
            "state": record.state.as_str(),
            "expiresAt": record.expires_at,
            "calls": calls,
            "parentCheckoutUntouched": true
        }),
    );
    evidence.snapshot(h.state.pool().as_ref()).await;
    h.stop().await;
}

const PAUSE_CRITERION: &str = "The paused script finishes and the Workflow resumes.";

/// One script node returning `{ok: true}` after `source` runs, with node and final validators.
fn pausable_graph(source: &str) -> Value {
    let validator = |pointer: &str| {
        json!({
            "source": format!("const passed = String({pointer}).includes('true'); return {{passed, summary: passed ? 'The script returned.' : 'The script returned nothing.', criteria: input.criteria.map(criterion => ({{criterion, passed, evidence: [{{nodeId: 'run', quote: 'true'}}]}}))}};"),
            "criteria": [PAUSE_CRITERION]
        })
    };
    json!({
        "schemaVersion": 4,
        "objective": "Run a script that outlives a pause",
        "criteria": [PAUSE_CRITERION],
        "maxConcurrency": 1,
        "nodes": [{
            "id": "run",
            "capability": "script",
            "instructions": "Run until the script returns.",
            "dependsOn": [],
            "inputs": [],
            "outputs": [],
            "timeoutSeconds": 60,
            "maxAttempts": 1,
            "script": {"source": format!("{source} return {{ok: true}};")},
            "validator": validator("JSON.stringify(input.value)"),
            "inputSchema": closed_object(json!({}), &[]),
            "outputSchema": closed_object(json!({"ok": {"type": "boolean"}}), &["ok"])
        }],
        "edges": [],
        "validator": validator("input.inputs.outputs.run")
    })
}

async fn workflow_command(api: &Signed, workflow_id: &str, action: &str) -> Value {
    let version =
        api.get(&format!("/api/workflows/{workflow_id}")).await["workflowVersion"].clone();
    let (status, response) = api
        .call(
            Method::POST,
            &format!("/api/workflows/{workflow_id}/commands"),
            Some(json!({"commandId": format!("{workflow_id}-{action}"), "expectedVersion": version, "action": action})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{action}: {response}");
    response
}

/// The Workflow once `done` holds for it; panics with its last state after 30 s.
async fn wait_workflow(api: &Signed, workflow_id: &str, done: impl Fn(&Value) -> bool) -> Value {
    let mut last = Value::Null;
    let waited = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let (status, workflow) = api
                .call(Method::GET, &format!("/api/workflows/{workflow_id}"), None)
                .await;
            // The phase row is visible before its Workflow becomes readable.
            if status == StatusCode::NOT_FOUND {
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
            assert!(
                status.is_success(),
                "GET workflow {workflow_id}: {status} {workflow}"
            );
            last = workflow;
            if done(&last) {
                return last.clone();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    waited.unwrap_or_else(|_| {
        panic!("Workflow {workflow_id} did not reach the expected state: {last}")
    })
}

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

fn offers(workflow: &Value, action: &str) -> bool {
    workflow["availableActions"]
        .as_array()
        .is_some_and(|actions| actions.iter().any(|a| a == action))
}

/// Holds `workflow_id` paused for `hold` and asserts the running attempt survives it.
async fn assert_pause_keeps_attempt(api: &Signed, workflow_id: &str, hold: Duration) -> Value {
    let paused = workflow_command(api, workflow_id, "pause").await;
    assert_eq!(paused["state"], "waiting_for_input", "{paused}");
    assert_eq!(paused["reason"], "paused", "{paused}");
    tokio::time::sleep(hold).await;
    let held = api.get(&format!("/api/workflows/{workflow_id}")).await;
    assert_eq!(
        held["state"], "waiting_for_input",
        "pause must hold: {held}"
    );
    assert_eq!(attempt(&held, "run")["status"], "running", "{held}");
    assert!(offers(&held, "resume"), "{held}");
    let finished = wait_workflow(api, workflow_id, |w| {
        attempt(w, "run")["status"] != "running"
    })
    .await;
    assert_eq!(
        attempt(&finished, "run")["status"],
        "succeeded",
        "{finished}"
    );
    assert_eq!(finished["state"], "waiting_for_input", "{finished}");
    assert_eq!(finished["reason"], "paused", "{finished}");
    assert!(offers(&finished, "resume"), "{finished}");
    finished
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pausing_a_task_workflow_lets_its_busy_script_finish_and_resume_completes_it() {
    let mut h = Harness::start().await;
    let mut evidence = Evidence::new(
        "script_workflows_pause_busy_script",
        "script_workflows::pausing_a_task_workflow_lets_its_busy_script_finish_and_resume_completes_it",
    );
    let project_id = h.project("Busy script pause project").await;
    let graph = pausable_graph("const end = Date.now() + 5000; while (Date.now() < end) {}");
    let (status, process) = h
        .api
        .call(
            Method::POST,
            "/api/processes",
            Some(process_body(0, graph, PAUSE_CRITERION)),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{process}");
    let process_id = process["id"].as_str().expect("process id");
    let (status, approved) = h
        .api
        .call(
            Method::POST,
            &format!("/api/processes/{process_id}/approve"),
            Some(json!({"expectedVersion": 1})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    let task = h
        .api
        .post(
            "/api/tasks",
            json!({
                "commandId": "busy-script-pause-create",
                "expectedVersion": 0,
                "title": "Run a busy script that outlives a pause",
                "request": "Run the pinned script and survive a pause.",
                "criteria": [PAUSE_CRITERION],
                "projectId": project_id,
                "workflowSelection": "pinned",
                "preferredProcessId": process_id
            }),
        )
        .await;
    let task_id = task["id"].as_str().expect("Task ID");
    start_task(&h.api, task_id, "busy-script-pause").await;
    let workflow_id = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let task = h.api.get(&format!("/api/tasks/{task_id}")).await;
            if let Some(id) = task["phases"][0]["workflowId"].as_str() {
                return id.to_owned();
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("Task Workflow");
    let running = wait_workflow(&h.api, &workflow_id, script_running).await;
    evidence.record("script_running_before_pause", running);

    let finished = assert_pause_keeps_attempt(&h.api, &workflow_id, Duration::from_secs(2)).await;
    evidence.record("attempt_succeeded_while_paused", finished);

    let resumed = workflow_command(&h.api, &workflow_id, "resume").await;
    assert_eq!(resumed["state"], "executing", "{resumed}");
    let completed = wait_workflow(&h.api, &workflow_id, |w| w["state"] != "executing").await;
    assert_eq!(completed["state"], "completed", "{completed}");
    evidence.record("resumed_workflow_completed", completed);
    evidence.snapshot(h.state.pool().as_ref()).await;
    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pausing_a_task_workflow_keeps_the_task_running_and_resume_completes_it() {
    let mut h = Harness::start().await;
    let mut evidence = Evidence::new(
        "script_workflows_pause_task",
        "script_workflows::pausing_a_task_workflow_keeps_the_task_running_and_resume_completes_it",
    );
    let project_id = h.project("Task pause project").await;
    let sleep = "const run = await rd.call('exec.process', {workspaceId: rd.context.workflow.workspaceId, argv: ['/bin/sleep', '4'], timeoutMs: 30000, mode: 'oneshot'}); \
        if (run.status !== 'accepted') throw new Error('sleep was not accepted'); \
        let state = 'running'; \
        for (let i = 0; i < 40 && !['succeeded', 'failed', 'cancelled', 'expired', 'unknown'].includes(state); i++) { \
          const waited = await rd.call('execution.wait', {executionId: run.executionId, cursor: 1000000, timeoutMs: 1000}); \
          state = waited.data && waited.data.state || state; } \
        if (state !== 'succeeded') throw new Error('sleep ended ' + state);";
    let graph = pausable_graph(sleep);
    let (status, process) = h
        .api
        .call(
            Method::POST,
            "/api/processes",
            Some(process_body(0, graph, PAUSE_CRITERION)),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{process}");
    let process_id = process["id"].as_str().expect("process id").to_owned();
    let (status, approved) = h
        .api
        .call(
            Method::POST,
            &format!("/api/processes/{process_id}/approve"),
            Some(json!({"expectedVersion": 1})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    let task = h
        .api
        .post(
            "/api/tasks",
            json!({
                "commandId": "task-pause-create",
                "expectedVersion": 0,
                "title": "Run a script that outlives a pause",
                "request": "Run the pinned script and survive a pause.",
                "criteria": [PAUSE_CRITERION],
                "projectId": project_id,
                "workflowSelection": "pinned",
                "preferredProcessId": process_id
            }),
        )
        .await;
    let task_id = task["id"].as_str().expect("Task ID").to_owned();
    start_task(&h.api, &task_id, "task-pause").await;
    let workflow_id = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let task = h.api.get(&format!("/api/tasks/{task_id}")).await;
            if let Some(id) = task["phases"][0]["workflowId"].as_str() {
                return id.to_owned();
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("Task Workflow");
    let running = wait_workflow(&h.api, &workflow_id, script_running).await;
    evidence.record("script_running_before_pause", running);

    let finished = assert_pause_keeps_attempt(&h.api, &workflow_id, Duration::from_secs(2)).await;
    let task = h.api.get(&format!("/api/tasks/{task_id}")).await;
    assert_eq!(
        task["state"], "running",
        "a paused child keeps its Task running: {task}"
    );
    evidence.record(
        "attempt_succeeded_while_paused",
        json!({"workflow": finished, "task": task}),
    );

    let resumed = workflow_command(&h.api, &workflow_id, "resume").await;
    assert_eq!(resumed["state"], "executing", "{resumed}");
    let terminal = wait_for_task_terminal(&h.api, &task_id).await;
    assert_eq!(terminal["state"], "completed", "{terminal}");
    evidence.record("resumed_task_completed", terminal);
    evidence.snapshot(h.state.pool().as_ref()).await;
    h.stop().await;
}
