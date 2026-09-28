//! A recorded LLM that turns a user message `{"tool": ..., "args": ...}` into
//! one call of that tool, `{"calls": [{"tool", "args"}, ...]}` into one
//! response with all of them, or `{"steps": [[...], [...]]}` into one response
//! per step, and a signed server wired to it.
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use reqwest::Method;
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

use super::signed::{serve, Signed};

const SECRET: &str = "tool-llm-operator-secret";

pub type Requests = Arc<Mutex<Vec<Value>>>;

#[derive(Clone, Default)]
pub struct Llm {
    pub requests: Requests,
    /// Plan node and Verifier requests, in order.
    pub plan_requests: Requests,
    /// The Verifier fails every criterion containing this text.
    pub fail_criteria_with: Arc<Mutex<Option<String>>>,
    /// When set, every tool call carries this id (empty: none) instead of a fresh one.
    pub call_id: Arc<Mutex<Option<String>>>,
    /// Requests whose system prompt contains this text get HTTP 429.
    pub rate_limit_system_with: Arc<Mutex<Option<String>>>,
}

fn text(content: &str) -> String {
    let chunk =
        json!({"choices": [{"index": 0, "delta": {"content": content}, "finish_reason": "stop"}]});
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

/// A Plan node answers with its instructions; the Verifier cites them.
fn plan_reply(llm: &Llm, request: &Value) -> String {
    let instructions = request["instructions"].as_str().unwrap_or_default();
    if !instructions.starts_with("Evaluate every success criterion") {
        return format!("Done: {instructions}");
    }
    let fail = llm.fail_criteria_with.lock().unwrap().clone();
    let outputs = request["inputs"]["outputs"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let (node, quote) = outputs.iter().next().expect("node outputs");
    let criteria: Vec<Value> = request["criteria"]
        .as_array()
        .expect("criteria")
        .iter()
        .map(|criterion| {
            let failed = fail
                .as_deref()
                .is_some_and(|marker| criterion.as_str().unwrap_or_default().contains(marker));
            json!({"criterion": criterion, "passed": !failed,
                   "evidence": [{"nodeId": node, "quote": quote}]})
        })
        .collect();
    let passed = criteria.iter().all(|c| c["passed"] == true);
    json!({"passed": passed, "criteria": criteria, "summary": "checked"}).to_string()
}

/// Requests without tools are Plan nodes or Knowledge extraction (no facts).
async fn recorded_llm(State(llm): State<Llm>, Json(body): Json<Value>) -> Response {
    let limited = llm.rate_limit_system_with.lock().unwrap().clone();
    let system = body["messages"][0]["content"].as_str().unwrap_or_default();
    if limited.is_some_and(|marker| system.contains(&marker)) {
        return (StatusCode::TOO_MANY_REQUESTS, "slow down").into_response();
    }
    recorded_reply(llm, body).await.into_response()
}

async fn recorded_reply(llm: Llm, body: Value) -> String {
    if body["tools"].as_array().is_none_or(Vec::is_empty) {
        let user = body["messages"]
            .as_array()
            .and_then(|all| all.iter().rev().find(|m| m["role"] == "user"))
            .and_then(|m| m["content"].as_str())
            .and_then(|content| serde_json::from_str::<Value>(content).ok());
        return match user.filter(|request| request.get("criteria").is_some()) {
            Some(request) => {
                llm.plan_requests.lock().unwrap().push(request.clone());
                text(&plan_reply(&llm, &request))
            }
            None => text("[]"),
        };
    }
    let requests = llm.requests.clone();
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    requests.lock().unwrap().push(body);
    let last = messages.last().cloned().unwrap_or_default();
    let call: Option<Value> = next_step(&messages).or_else(|| {
        (last["role"] == "user")
            .then(|| json_in(&last))
            .flatten()
            .filter(|request| request.get("steps").is_none())
    });
    let fixed_id = llm.call_id.lock().unwrap().clone();
    let chunk = match call {
        Some(call) => {
            let calls = call["calls"]
                .as_array()
                .cloned()
                .unwrap_or_else(|| vec![call]);
            let tool_calls: Vec<Value> = calls
                .iter()
                .enumerate()
                .map(|(index, call)| {
                    json!({
                        "index": index,
                        "id": fixed_id.clone().unwrap_or_else(|| format!("call_{}", uuid::Uuid::new_v4().simple())),
                        "type": "function",
                        "function": {"name": call["tool"], "arguments": call["args"].to_string()},
                    })
                })
                .collect();
            json!({"choices": [{"index": 0, "delta": {"tool_calls": tool_calls},
                                "finish_reason": "tool_calls"}]})
        }
        None => {
            json!({"choices": [{"index": 0, "delta": {"content": "done"}, "finish_reason": "stop"}]})
        }
    };
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

fn json_in(message: &Value) -> Option<Value> {
    let content = message["content"].as_str()?;
    let start = content.find("{\"")?;
    let end = content.rfind('}')?;
    serde_json::from_str(&content[start..=end]).ok()
}

/// The calls of the next unanswered step when the latest request is `{"steps": ...}`.
fn next_step(messages: &[Value]) -> Option<Value> {
    let (at, request) = messages
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, message)| message["role"] == "user")
        .find_map(|(at, message)| json_in(message).map(|request| (at, request)))?;
    let answered = messages[at..]
        .iter()
        .filter(|m| m["role"] == "assistant")
        .count();
    let calls = request["steps"].get(answered)?.clone();
    Some(json!({"calls": calls}))
}

pub struct ToolHarness {
    pub api: Signed,
    pub requests: Requests,
    pub llm: Llm,
    pub state: rushdino_server::AppState,
}

impl ToolHarness {
    /// `configure` adjusts the config after the recorded provider is set.
    pub async fn start(home: &Path, configure: impl FnOnce(&mut AppConfig)) -> Self {
        Self::start_with_credentials(home, configure, |_| {}).await
    }

    /// Like `start`, with `credentials` adjusting the secrets the server starts with.
    pub async fn start_with_credentials(
        home: &Path,
        configure: impl FnOnce(&mut AppConfig),
        credentials: impl FnOnce(&mut CredentialsConfig),
    ) -> Self {
        let recorded = Llm::default();
        let requests = recorded.requests.clone();
        let llm = serve(
            Router::new()
                .route("/v1/chat/completions", post(recorded_llm))
                .with_state(recorded.clone()),
        )
        .await;
        rushdino_common::init::ensure_rushdino_dir_at(home).expect("home");
        let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
        config.profiles = vec![ProviderProfile {
            id: "recorded".to_owned(),
            name: "recorded".to_owned(),
            provider_kind: Provider::Ollama,
            auth_method: AuthMethod::None,
            default_model: "recorded".to_owned(),
            base_url: Some(llm),
        }];
        config.default_profile_id = Some("recorded".to_owned());
        config.security.hmac_auth_enabled = true;
        configure(&mut config);
        let mut secrets = CredentialsConfig {
            api_secret: Some(SECRET.to_owned()),
            ..Default::default()
        };
        credentials(&mut secrets);
        let (app, state) = super::build_test_app_with_state(home, config, secrets).await;
        Self {
            api: Signed::new(serve(app).await, SECRET),
            requests,
            llm: recorded,
            state,
        }
    }

    /// Runs one turn that calls `tool` and returns what the tool gave the model.
    pub async fn tool(&self, conversation: &str, tool: &str, args: Value) -> String {
        self.turn(conversation, json!({"tool": tool, "args": args}))
            .await;
        let requests = self.requests.lock().unwrap();
        requests
            .last()
            .and_then(|request| request["messages"].as_array())
            .and_then(|all| all.iter().rev().find(|m| m["role"] == "tool"))
            .and_then(|m| m["content"].as_str())
            .expect("tool result")
            .to_owned()
    }

    /// Runs one turn whose single response makes every call in `calls`; returns
    /// that response's tool calls and the tool messages the model got back, in order.
    pub async fn tools(
        &self,
        conversation: &str,
        calls: Vec<(&str, Value)>,
    ) -> (Value, Vec<Value>) {
        let calls: Vec<Value> = calls
            .into_iter()
            .map(|(tool, args)| json!({"tool": tool, "args": args}))
            .collect();
        self.turn(conversation, json!({"calls": calls})).await;
        let requests = self.requests.lock().unwrap();
        let messages = requests
            .last()
            .and_then(|request| request["messages"].as_array())
            .cloned()
            .expect("follow-up request");
        let assistant = messages
            .iter()
            .rposition(|m| m["role"] == "assistant")
            .expect("assistant tool calls");
        (
            messages[assistant]["tool_calls"].clone(),
            messages[assistant + 1..].to_vec(),
        )
    }

    /// Runs one turn that makes the calls of each step in its own response, and
    /// returns every tool message the model got back, in order.
    pub async fn steps(&self, conversation: &str, steps: Vec<Vec<(&str, Value)>>) -> Vec<Value> {
        let steps: Vec<Vec<Value>> = steps
            .into_iter()
            .map(|calls| {
                calls
                    .into_iter()
                    .map(|(tool, args)| json!({"tool": tool, "args": args}))
                    .collect()
            })
            .collect();
        self.turn(conversation, json!({"steps": steps})).await;
        let requests = self.requests.lock().unwrap();
        let messages = requests
            .last()
            .and_then(|request| request["messages"].as_array())
            .cloned()
            .expect("final request");
        let user = messages
            .iter()
            .rposition(|m| {
                m["role"] == "user" && json_in(m).is_some_and(|v| v.get("steps").is_some())
            })
            .expect("steps message");
        messages[user..]
            .iter()
            .filter(|m| m["role"] == "tool")
            .cloned()
            .collect()
    }

    async fn turn(&self, conversation: &str, message: Value) {
        let message = message.to_string();
        let (status, run) = self
            .api
            .call(
                Method::POST,
                "/api/runs",
                Some(json!({"message": message, "conversationId": conversation})),
            )
            .await;
        assert!(status.is_success(), "{run}");
        let id = run["id"].as_str().expect("run id");
        let waited = self
            .api
            .get(&format!(
                "/api/runs/{id}/wait?timeoutMs=30000&requireTerminal=true"
            ))
            .await;
        assert_eq!(waited["state"], "completed", "{waited}");
    }

    pub async fn create_project(&self, name: &str) -> (String, String) {
        let project = self.api.post("/api/projects", json!({"name": name})).await["id"]
            .as_str()
            .expect("project id")
            .to_owned();
        let conversation = self
            .api
            .post(&format!("/api/projects/{project}/conversations"), json!({}))
            .await["id"]
            .as_str()
            .expect("conversation id")
            .to_owned();
        (project, conversation)
    }
}
