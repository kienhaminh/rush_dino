//! A Plan run binds its Epoch when it is admitted, not at its first node
//! launch. A blocker Plan holds every dispatcher slot, so the target Plan
//! stays admitted but unlaunched while the test edits agents:
//! - Plan detail has `epochId` right after Start, before any node launches;
//! - an agent edit after Start does not reach the node prompt;
//! - a node naming an agent created after Start fails with `agent_not_in_epoch`;
//! - a scheduled Run started by cron binds its own Epoch.
//! Writes the timeline to `$CARGO_TARGET_TMPDIR/plan_run_admission_epoch.json`.
//!
//! Failure modes this guards:
//! - the Epoch is bound at first launch, so edits between Start and launch
//!   enter the Run;
//! - a missing agent fails with a generic validation error;
//! - scheduled Runs start without an Epoch.
use crate::support;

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
use rushdino_security::auth_hmac::{canonical_message, compute_hmac};
use serde_json::{json, Value};
use tokio::{net::TcpListener, sync::Semaphore};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
};

const SECRET: &str = "plan-admission-epoch-secret";
const AGENT_MARKER: &str = "ADMISSION_EPOCH_AGENT_MARKER";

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

fn text_of(message: &Value) -> String {
    match &message["content"] {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect(),
        _ => String::new(),
    }
}

fn node(id: &str, agent: &str, instructions: &str) -> Value {
    json!({
        "id": id, "capability": "agent", "agentId": agent, "instructions": instructions,
        "dependsOn": [], "inputs": [], "outputs": [format!("{id}-out")],
        "timeoutSeconds": 60, "maxAttempts": 1,
    })
}

fn graph(name: &str) -> Value {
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
        _ => (vec![node("a", "software-engineer", "Write part A.")], 1),
    };
    json!({
        "schemaVersion": 2,
        "objective": format!("Run the {name} plan"),
        "criteria": ["The output is written"],
        "maxConcurrency": concurrency,
        "nodes": nodes,
    })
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
    if system.contains("isolated plan node") {
        if last_user.contains("Evaluate every success criterion") {
            return reply(&verification(&last_user), None);
        }
        if last_user.contains("Hold.") {
            record("blocker");
            mock.release.acquire().await.expect("release").forget();
            return reply("Held.", None);
        }
        record("node");
        return reply("Part A: the opening.", None);
    }
    if last["role"] == "tool" {
        return reply("Plan drafted.", None);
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
                "function": {"name": "plan", "arguments": arguments.to_string()},
            }]}, "finish_reason": "tool_calls"}],
        }),
    };
    let usage = json!({
        "id": "x", "object": "chat.completion.chunk", "choices": [],
        "usage": {"prompt_tokens": 100, "completion_tokens": 10, "total_tokens": 110},
    });
    format!("data: {delta}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

async fn serve(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    format!("http://{addr}")
}

fn authorization(method: &str, path: &str, body: &[u8]) -> String {
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock after epoch")
        .as_secs();
    let nonce = uuid::Uuid::new_v4().to_string();
    let signature = compute_hmac(
        SECRET.as_bytes(),
        &canonical_message(timestamp, &nonce, method, path, body),
    );
    format!("HMAC-SHA256 {timestamp}.{nonce}.{signature}")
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
                authorization(method.as_str(), path, &bytes),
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

    /// Asks the chat to draft the named graph and returns the new Plan.
    async fn draft(&self, name: &str) -> Value {
        let before: Vec<Value> = self.get("/api/plans").await["items"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let ws_url = self.base.replacen("http://", "ws://", 1) + "/api/ws/chat";
        let mut request = ws_url.into_client_request().expect("websocket request");
        request.headers_mut().insert(
            "authorization",
            authorization("GET", "/api/ws/chat", b"").parse().unwrap(),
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
                    Some("assistant_message") if payload.get("plan_id").is_none() => return,
                    Some("error") => panic!("draft {name} failed: {payload}"),
                    _ => {}
                }
            }
            panic!("socket closed before the reply");
        })
        .await
        .expect("reply within timeout");
        let _ = socket.close(None).await;
        self.get("/api/plans").await["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| !before.iter().any(|b| b["planId"] == item["planId"]))
            .unwrap_or_else(|| panic!("draft {name} created no plan"))
            .clone()
    }

    async fn start(&self, plan: &Value) -> Value {
        let id = plan["planId"].as_str().expect("planId");
        self.request(
            reqwest::Method::POST,
            &format!("/api/plans/{id}/commands"),
            Some(json!({"action": "start", "commandId": format!("start-{id}"), "expectedVersion": plan["planVersion"]})),
        )
        .await;
        self.get(&format!("/api/plans/{id}")).await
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

    async fn wait_for_plan(&self, id: &str, state: &str) -> Value {
        for _ in 0..200 {
            let detail = self.get(&format!("/api/plans/{id}")).await;
            if detail["state"] == state {
                return detail;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("plan {id} never reached {state}");
    }
}

#[tokio::test]
async fn plan_runs_bind_their_epoch_at_admission() {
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
    config.default_profile_id = Some("admission-mock".to_owned());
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
    let app = support::build_test_app(home.path(), config, credentials).await;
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

    let target = h.draft("target").await;
    let target_id = target["planId"].as_str().unwrap().to_owned();
    let admitted = h.start(&target).await;
    let epoch = admitted["epochId"].clone();
    assert!(epoch.is_string(), "no epochId at admission: {admitted}");
    assert!(
        h.mock.labelled("node").is_empty(),
        "a target node launched while every slot was held"
    );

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
    h.mock.release.add_permits(64);

    let failed = h.wait_for_plan(&target_id, "failed").await;
    assert_eq!(failed["epochId"], epoch, "{failed}");
    let node_a = h.mock.labelled("node");
    assert_eq!(node_a.len(), 1, "only node A reaches the provider");
    let system_a = text_of(&node_a[0]["messages"][0]);
    assert!(
        system_a.contains("offline smoke-test agent") && !system_a.contains(AGENT_MARKER),
        "an edit after Start reached the node: {system_a}"
    );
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
    let template_id = template["planId"].as_str().unwrap().to_owned();
    let job = h
        .request(
            reqwest::Method::POST,
            "/api/cron",
            Some(json!({
                "name": "scheduled template",
                "schedule": {"kind": "at", "run_at": "2099-01-01T00:00:00Z"},
                "target": {"kind": "plan_run", "plan_id": template_id},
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
    let scheduled_id = run["planId"].as_str().expect("scheduled planId").to_owned();
    let scheduled = h.get(&format!("/api/plans/{scheduled_id}")).await;
    assert!(scheduled["epochId"].is_string(), "{scheduled}");
    let template_detail = h.get(&format!("/api/plans/{template_id}")).await;
    assert!(template_detail["epochId"].is_null(), "{template_detail}");

    let artifact = json!({
        "targetPlan": target_id,
        "epochAtAdmission": epoch,
        "epochAtEnd": failed["epochId"],
        "nodeAWithoutEdit": true,
        "missingAgentError": b_error,
        "scheduledPlan": scheduled_id,
        "scheduledEpoch": scheduled["epochId"],
    });
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("plan_run_admission_epoch.json");
    std::fs::write(&path, serde_json::to_string_pretty(&artifact).unwrap())
        .expect("write artifact");
}
