//! A Workflow run binds its Epoch when it is admitted, not at its first node
//! launch. A blocker Workflow holds every dispatcher slot, so the target Workflow
//! stays admitted but unlaunched while the test edits agents:
//! - Workflow detail has `epochId` right after Start, before any node launches;
//! - an agent edit after Start does not reach the node prompt;
//! - root Project AGENTS instructions reach both node capabilities and stay frozen;
//! - a node naming an agent created after Start fails with `agent_not_in_epoch`;
//! - a scheduled Run started by cron binds its own Epoch;
//! - pins made after Start reach both node capabilities at launch, outside the cached
//!   system prompt: the bound Project's and global ones, never another Project's.
//!
//! Writes the timeline to `$CARGO_TARGET_TMPDIR/workflow_run_admission_epoch.json`.
//!
//! Failure modes this guards:
//! - the Epoch is bound at first launch, so edits between Start and launch
//!   enter the Run;
//! - a Project binding is ignored at admission or nodes read Project instructions live;
//! - a missing agent fails with a generic validation error;
//! - scheduled Runs start without an Epoch;
//! - a Workflow node runs without the user's pinned instructions, or with another
//!   Project's, or they enter the cached system prompt.
use crate::support;
use crate::support::text_of;
use crate::support::{signed, signed::serve};

use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{extract::State, routing::post, Json, Router};
use futures::{SinkExt, StreamExt};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use tokio::sync::Semaphore;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
};

const SECRET: &str = "workflow-admission-epoch-secret";
const AGENT_MARKER: &str = "ADMISSION_EPOCH_AGENT_MARKER";
const PROJECT_MARKER: &str = "ADMISSION_EPOCH_PROJECT_MARKER";
const PROJECT_PIN: &str = "Run cargo fmt before every commit in this repo.";
const GLOBAL_PIN: &str = "Answer me in Vietnamese.";
const OTHER_PIN: &str = "Never touch the billing tables.";

#[derive(Clone)]
struct Mock {
    requests: Arc<Mutex<Vec<(String, Value)>>>,
    release: Arc<Semaphore>,
}

impl Mock {
    fn labelled(&self, label: &str) -> Vec<Value> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(l, _)| l == label)
            .map(|(_, body)| body.clone())
            .collect()
    }
}

fn node(id: &str, agent: &str, instructions: &str) -> Value {
    json!({
        "id": id, "capability": "agent", "agentId": agent, "instructions": instructions,
        "dependsOn": [], "inputs": [], "outputs": [format!("{id}-out")],
        "timeoutSeconds": 60, "maxAttempts": 1,
    })
}

fn session_node(id: &str, agent: &str, instructions: &str) -> Value {
    json!({
        "id": id, "capability": "agent_session", "agentId": agent, "instructions": instructions,
        "dependsOn": [], "inputs": [], "outputs": [],
        "inputSchema": {"type": "object"},
        "outputSchema": {
            "type": "object", "properties": {"result": {"type": "string"}},
            "required": ["result"], "additionalProperties": false
        },
        "timeoutSeconds": 60, "maxAttempts": 1,
    })
}

fn graph(name: &str) -> Value {
    let schema_version = if name == "sessiontarget" { 3 } else { 2 };
    let (nodes, concurrency) = match name {
        "blockers" => (
            (1..=4)
                .map(|n| node(&format!("h{n}"), "software-engineer", "Hold."))
                .collect(),
            4,
        ),
        "target" => (
            vec![
                node("a", "software-engineer", "Write part A."),
                node("b", "late-agent", "Write part B."),
            ],
            1,
        ),
        "sessiontarget" => (
            vec![session_node(
                "session",
                "software-engineer",
                "Write the session result.",
            )],
            1,
        ),
        _ => (vec![node("a", "software-engineer", "Write part A.")], 1),
    };
    let mut graph = json!({
        "schemaVersion": schema_version,
        "objective": format!("Run the {name} workflow"),
        "criteria": ["The output is written"],
        "maxConcurrency": concurrency,
        "nodes": nodes,
    });
    if schema_version == 3 {
        graph["input"] = json!({});
        graph["inputSchema"] = json!({"type": "object"});
        graph["edges"] = json!([]);
    }
    graph
}

fn verification(user: &str) -> String {
    let request: Value = serde_json::from_str(user).expect("verify request JSON");
    let outputs = request["inputs"]["outputs"].as_object().expect("outputs");
    let (node, quote) = outputs.iter().next().expect("an output");
    let criteria: Vec<Value> = request["criteria"]
        .as_array()
        .expect("criteria")
        .iter()
        .map(|criterion| {
            json!({"criterion": criterion, "passed": true, "evidence": [{"nodeId": node, "quote": quote}]})
        })
        .collect();
    json!({"passed": true, "criteria": criteria, "summary": "Written."}).to_string()
}

async fn completions(State(mock): State<Mock>, Json(body): Json<Value>) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let system = text_of(&messages[0]);
    let last = messages.last().cloned().unwrap_or_default();
    let last_user = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .map(text_of)
        .unwrap_or_default();
    let record = |label: &str| {
        mock.requests
            .lock()
            .unwrap()
            .push((label.to_owned(), body.clone()))
    };
    if system.contains("isolated workflow node")
        || system.contains("isolated agent session for one persisted Workflow node")
    {
        if last_user.contains("Evaluate every success criterion") {
            return reply(&verification(&last_user), None);
        }
        if last_user.contains("Hold.") {
            record("blocker");
            mock.release.acquire().await.expect("release").forget();
            return reply("Held.", None);
        }
        if system.contains("isolated agent session for one persisted Workflow node") {
            record("session_node");
            return reply(r#"{"result":"Part A: the opening."}"#, None);
        } else {
            record("node");
        }
        return reply("Part A: the opening.", None);
    }
    if last["role"] == "tool" {
        return reply("Workflow drafted.", None);
    }
    if let Some(name) = last_user.strip_prefix("draft ") {
        return reply("", Some(json!({"action": "create", "graph": graph(name)})));
    }
    reply("Noted.", None)
}

fn reply(content: &str, tool: Option<Value>) -> String {
    let delta = match tool {
        None => json!({
            "id": "x", "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"content": content}, "finish_reason": "stop"}],
        }),
        Some(arguments) => json!({
            "id": "x", "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"tool_calls": [{
                "index": 0, "id": format!("call_{}", uuid::Uuid::new_v4().simple()), "type": "function",
                "function": {"name": "workflow", "arguments": arguments.to_string()},
            }]}, "finish_reason": "tool_calls"}],
        }),
    };
    let usage = json!({
        "id": "x", "object": "chat.completion.chunk", "choices": [],
        "usage": {"prompt_tokens": 100, "completion_tokens": 10, "total_tokens": 110},
    });
    format!("data: {delta}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

struct Harness {
    base: String,
    client: reqwest::Client,
    mock: Mock,
}

impl Harness {
    async fn request(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Value {
        let bytes = body
            .map(|body| serde_json::to_vec(&body).expect("serialize body"))
            .unwrap_or_default();
        let response = self
            .client
            .request(method.clone(), format!("{}{path}", self.base))
            .header("content-type", "application/json")
            .header(
                "authorization",
                signed::authorization(SECRET, method.as_str(), path, &bytes),
            )
            .body(bytes)
            .send()
            .await
            .expect("request");
        let status = response.status();
        let body: Value = response.json().await.unwrap_or(Value::Null);
        assert!(status.is_success(), "{path}: {status} {body}");
        body
    }

    async fn get(&self, path: &str) -> Value {
        self.request(reqwest::Method::GET, path, None).await
    }

    /// Asks the chat to draft the named graph and returns the new Workflow.
    async fn draft(&self, name: &str) -> Value {
        let before: Vec<Value> = self.get("/api/workflows").await["items"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let ws_url = self.base.replacen("http://", "ws://", 1) + "/api/ws/chat";
        let mut request = ws_url.into_client_request().expect("websocket request");
        request.headers_mut().insert(
            "authorization",
            signed::authorization(SECRET, "GET", "/api/ws/chat", b"")
                .parse()
                .unwrap(),
        );
        let (mut socket, _) = connect_async(request).await.expect("connect websocket");
        socket
            .send(Message::Text(
                json!({"conversation_id": "desktop", "message": format!("draft {name}")})
                    .to_string(),
            ))
            .await
            .expect("send chat");
        tokio::time::timeout(Duration::from_secs(20), async {
            while let Some(Ok(frame)) = socket.next().await {
                let Message::Text(text) = frame else { continue };
                let payload: Value = serde_json::from_str(&text).unwrap_or_default();
                match payload["type"].as_str() {
                    Some("assistant_message") if payload.get("workflow_id").is_none() => return,
                    Some("error") => panic!("draft {name} failed: {payload}"),
                    _ => {}
                }
            }
            panic!("socket closed before the reply");
        })
        .await
        .expect("reply within timeout");
        let _ = socket.close(None).await;
        self.get("/api/workflows").await["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| !before.iter().any(|b| b["workflowId"] == item["workflowId"]))
            .unwrap_or_else(|| panic!("draft {name} created no workflow"))
            .clone()
    }

    async fn start(&self, workflow: &Value) -> Value {
        let id = workflow["workflowId"].as_str().expect("workflowId");
        self.request(
            reqwest::Method::POST,
            &format!("/api/workflows/{id}/commands"),
            Some(json!({"action": "start", "commandId": format!("start-{id}"), "expectedVersion": workflow["workflowVersion"]})),
        )
        .await;
        self.get(&format!("/api/workflows/{id}")).await
    }

    async fn wait_for(&self, what: &str, done: impl Fn(&Self) -> bool) {
        for _ in 0..200 {
            if done(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("timed out waiting for {what}");
    }

    async fn wait_for_workflow(&self, id: &str, state: &str) -> Value {
        for _ in 0..200 {
            let detail = self.get(&format!("/api/workflows/{id}")).await;
            if detail["state"] == state {
                return detail;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("workflow {id} never reached {state}");
    }
}

#[tokio::test]
async fn workflow_runs_bind_their_epoch_at_admission() {
    let home = tempfile::tempdir().expect("temp home");
    let mock = Mock {
        requests: Arc::default(),
        release: Arc::new(Semaphore::new(0)),
    };
    let mock_base = serve(
        Router::new()
            .route("/v1/chat/completions", post(completions))
            .with_state(mock.clone()),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("create home");
    let mut config =
        AppConfig::load_from_path(&home.path().join("config.toml")).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "admission-mock".to_owned(),
        name: "admission-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        default_model: "gpt-6-astra".to_owned(),
        base_url: Some(format!("{mock_base}/v1")),
    }];
    config.security.hmac_auth_enabled = true;
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "admission-mock".to_owned(),
        ProfileSecrets {
            api_key: Some("test-key".to_owned()),
            ..Default::default()
        },
    );
    let (app, state) = support::build_test_app_with_state(home.path(), config, credentials).await;
    let h = Harness {
        base: serve(app).await,
        client: reqwest::Client::new(),
        mock,
    };

    let blockers = h.draft("blockers").await;
    h.start(&blockers).await;
    h.wait_for("four held blocker nodes", |h| {
        h.mock.labelled("blocker").len() == 4
    })
    .await;

    let project_root = home.path().join("project-root");
    std::fs::create_dir_all(&project_root).expect("create Project root");
    std::fs::write(
        project_root.join("AGENTS.md"),
        format!("{PROJECT_MARKER}_V1: Keep the checked-in plan authoritative.\n"),
    )
    .expect("write Project instructions");
    let project = h
        .request(
            reqwest::Method::POST,
            "/api/projects",
            Some(json!({"name": "Workflow Prompt Project", "path": project_root})),
        )
        .await;
    let project_id = project["id"].as_str().expect("Project ID");

    let target = h.draft("target").await;
    let target_id = target["workflowId"].as_str().unwrap().to_owned();
    let session_target = h.draft("sessiontarget").await;
    let session_target_id = session_target["workflowId"].as_str().unwrap().to_owned();
    for workflow_id in [&target_id, &session_target_id] {
        sqlx::query(
            "INSERT INTO work_project_context (work_id,project_id,agent_id) VALUES (?,?,NULL)",
        )
        .bind(workflow_id)
        .bind(project_id)
        .execute(state.pool().as_ref())
        .await
        .expect("bind Workflow to Project");
    }
    let admitted = h.start(&target).await;
    let epoch = admitted["epochId"].clone();
    assert!(epoch.is_string(), "no epochId at admission: {admitted}");
    let session_admitted = h.start(&session_target).await;
    let session_epoch = session_admitted["epochId"].clone();
    assert!(
        session_epoch.is_string(),
        "no agent_session epochId at admission: {session_admitted}"
    );
    assert!(
        h.mock.labelled("node").is_empty(),
        "a target node launched while every slot was held"
    );
    assert!(h.mock.labelled("session_node").is_empty());

    std::fs::write(
        project_root.join("AGENTS.md"),
        format!("{PROJECT_MARKER}_V2: Use a different plan.\n"),
    )
    .expect("edit Project instructions after Start");

    let agents = home.path().join("agents");
    std::fs::write(
        agents.join("software-engineer.md"),
        format!("---\nname: software-engineer\ndescription: Edited agent\n---\n\n{AGENT_MARKER} replaced prompt.\n"),
    )
    .expect("edit agent");
    std::fs::write(
        agents.join("late-agent.md"),
        "---\nname: late-agent\ndescription: Created after Start\n---\n\nYou are late.\n",
    )
    .expect("create late agent");
    let other = h
        .request(
            reqwest::Method::POST,
            "/api/projects",
            Some(json!({"name": "Other Project"})),
        )
        .await;
    for (text, attribute, project) in [
        (PROJECT_PIN, "commit checks", Some(project_id)),
        (GLOBAL_PIN, "response language", None),
        (OTHER_PIN, "billing tables", other["id"].as_str()),
    ] {
        h.request(
            reqwest::Method::POST,
            "/api/pinned-instructions",
            Some(json!({"text": text, "attribute": attribute, "projectId": project})),
        )
        .await;
    }
    h.mock.release.add_permits(64);

    let failed = h.wait_for_workflow(&target_id, "failed").await;
    let session_completed = h.wait_for_workflow(&session_target_id, "completed").await;
    assert_eq!(failed["epochId"], epoch, "{failed}");
    assert_eq!(
        session_completed["epochId"], session_epoch,
        "{session_completed}"
    );
    let node_a = h.mock.labelled("node");
    assert_eq!(node_a.len(), 1, "only node A reaches the provider");
    let system_a = text_of(&node_a[0]["messages"][0]);
    assert!(
        system_a.contains("offline smoke-test agent")
            && system_a.contains(&format!("{PROJECT_MARKER}_V1"))
            && !system_a.contains(&format!("{PROJECT_MARKER}_V2"))
            && !system_a.contains(AGENT_MARKER),
        "the node did not receive the frozen Project instructions: {system_a}"
    );
    let session_node = h.mock.labelled("session_node");
    assert_eq!(session_node.len(), 1, "agent_session provider request");
    let session_system = text_of(&session_node[0]["messages"][0]);
    assert!(
        session_system.contains(&format!("{PROJECT_MARKER}_V1"))
            && !session_system.contains(&format!("{PROJECT_MARKER}_V2")),
        "agent_session did not receive the frozen Project instructions: {session_system}"
    );
    for (capability, request) in [("node", &node_a[0]), ("agent_session", &session_node[0])] {
        let messages = request["messages"].as_array().expect("messages");
        let system = text_of(&messages[0]);
        let context: String = messages[1..].iter().map(text_of).collect();
        assert!(
            context.contains("## Pinned instructions")
                && context.contains(PROJECT_PIN)
                && context.contains(GLOBAL_PIN)
                && !context.contains(OTHER_PIN),
            "{capability} did not get the Project's and global pins: {context}"
        );
        assert!(
            !system.contains(PROJECT_PIN) && !system.contains(GLOBAL_PIN),
            "{capability} pins entered the cached system prompt: {system}"
        );
    }
    let b_error = failed["attempts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|attempt| attempt["nodeId"] == "b")
        .and_then(|attempt| attempt["error"].as_str())
        .unwrap_or_else(|| panic!("node b has no failed attempt: {failed}"))
        .to_owned();
    assert_eq!(b_error, "agent_not_in_epoch: late-agent", "{failed}");

    let template = h.draft("template").await;
    let template_id = template["workflowId"].as_str().unwrap().to_owned();
    let job = h
        .request(
            reqwest::Method::POST,
            "/api/cron",
            Some(json!({
                "name": "scheduled template",
                "schedule": {"kind": "at", "run_at": "2099-01-01T00:00:00Z"},
                "target": {"kind": "workflow_run", "workflow_id": template_id},
            })),
        )
        .await;
    let job_id = job["id"]
        .as_str()
        .or_else(|| job["job"]["id"].as_str())
        .expect("cron job id")
        .to_owned();
    let run = h
        .request(
            reqwest::Method::POST,
            &format!("/api/cron/{job_id}/run"),
            None,
        )
        .await;
    let scheduled_id = run["workflowId"]
        .as_str()
        .expect("scheduled workflowId")
        .to_owned();
    let scheduled = h.get(&format!("/api/workflows/{scheduled_id}")).await;
    assert!(scheduled["epochId"].is_string(), "{scheduled}");
    let template_detail = h.get(&format!("/api/workflows/{template_id}")).await;
    assert!(template_detail["epochId"].is_null(), "{template_detail}");

    let artifact = json!({
        "targetPlan": target_id,
        "epochAtAdmission": epoch,
        "epochAtEnd": failed["epochId"],
        "nodeAWithoutEdit": true,
        "projectInstructionsFrozen": true,
        "agentSessionProjectInstructionsFrozen": true,
        "pinsReachBothCapabilities": true,
        "sessionPlan": session_target_id,
        "sessionEpoch": session_completed["epochId"],
        "missingAgentError": b_error,
        "scheduledPlan": scheduled_id,
        "scheduledEpoch": scheduled["epochId"],
    });
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("workflow_run_admission_epoch.json");
    std::fs::write(&path, serde_json::to_string_pretty(&artifact).unwrap())
        .expect("write artifact");
}
