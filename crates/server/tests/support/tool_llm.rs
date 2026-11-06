//! A recorded LLM that turns a user message `{"tool": ..., "args": ...}` into
//! one call of that tool, `{"calls": [{"tool", "args"}, ...]}` into one
//! response with all of them, or `{"steps": [[...], [...]]}` into one response
//! per step, and a signed server wired to it.
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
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
use tokio::sync::Notify;

use super::signed::{OwnedServer, Signed};

const SECRET: &str = "tool-llm-operator-secret";

pub type Requests = Arc<Mutex<Vec<Value>>>;
type PausedRequest = Arc<Mutex<Option<(String, Arc<ProviderBarrier>)>>>;
/// Answers a request it recognizes (by its whole body) with this text; others fall through.
pub type Responder = Arc<dyn Fn(&Value) -> Option<String> + Send + Sync>;

#[derive(Default)]
pub struct ProviderBarrier {
    started: Notify,
    release: Notify,
    consumed: AtomicBool,
    /// When set, every matching request waits, not only the first.
    hold_all: AtomicBool,
    matching: AtomicUsize,
}

impl ProviderBarrier {
    pub async fn wait_for_matching(&self, n: usize) {
        let arrived = async {
            while self.matching.load(Ordering::SeqCst) < n {
                let notified = self.started.notified();
                if self.matching.load(Ordering::SeqCst) >= n {
                    break;
                }
                notified.await;
            }
        };
        if tokio::time::timeout(std::time::Duration::from_secs(120), arrived)
            .await
            .is_err()
        {
            panic!(
                "expected {n} matching provider requests, saw {}",
                self.matching.load(Ordering::SeqCst)
            );
        }
    }

    pub async fn wait_for_request(&self) {
        self.wait_for_matching(1).await;
    }

    pub fn release(&self) {
        self.release.notify_one();
    }

    pub fn release_all(&self) {
        self.release.notify_waiters();
    }

    async fn wait_until_released(&self) {
        self.release.notified().await;
    }
}

#[derive(Clone, Default)]
pub struct Llm {
    pub requests: Requests,
    /// Workflow node and Verifier requests, in order.
    pub workflow_requests: Requests,
    /// The Verifier fails every criterion containing this text.
    pub fail_criteria_with: Arc<Mutex<Option<String>>>,
    /// When set, every tool call carries this id (empty: none) instead of a fresh one.
    pub call_id: Arc<Mutex<Option<String>>>,
    /// Requests whose system prompt contains this text get HTTP 429.
    pub rate_limit_system_with: Arc<Mutex<Option<String>>>,
    /// The next reply to finish is replaced by HTTP 500; set it while a
    /// paused request waits to make that request fail.
    pub fail_next_reply: Arc<std::sync::atomic::AtomicBool>,
    pub no_tools_reply: Arc<Mutex<Option<String>>>,
    pub final_replies: Arc<Mutex<std::collections::BTreeMap<String, String>>>,
    /// Consulted first for every request.
    pub responder: Arc<Mutex<Option<Responder>>>,
    pause_request: PausedRequest,
}

impl Llm {
    pub fn pause_request_containing(&self, marker: &str) -> Arc<ProviderBarrier> {
        self.pause_matching(marker, false)
    }

    /// Holds every request whose body contains `marker`, so several teammates
    /// can sit at the provider together.
    pub fn pause_every_request_containing(&self, marker: &str) -> Arc<ProviderBarrier> {
        self.pause_matching(marker, true)
    }

    fn pause_matching(&self, marker: &str, hold_all: bool) -> Arc<ProviderBarrier> {
        let barrier = Arc::new(ProviderBarrier::default());
        barrier.hold_all.store(hold_all, Ordering::SeqCst);
        *self.pause_request.lock().unwrap() = Some((marker.to_owned(), barrier.clone()));
        barrier
    }

    fn release_paused_request(&self) {
        if let Some((_, barrier)) = self.pause_request.lock().unwrap().as_ref() {
            barrier.release();
        }
    }
}

fn text(content: &str) -> String {
    let chunk =
        json!({"choices": [{"index": 0, "delta": {"content": content}, "finish_reason": "stop"}]});
    let usage = json!({"choices": [], "usage": {
        "prompt_tokens": 12,
        "completion_tokens": 3,
        "total_tokens": 15
    }});
    format!("data: {chunk}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

/// A Workflow node answers with its instructions; the Verifier cites them.
fn workflow_reply(llm: &Llm, request: &Value) -> String {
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

/// Requests without tools are Workflow nodes or Knowledge extraction (no facts).
async fn recorded_llm(State(llm): State<Llm>, Json(body): Json<Value>) -> Response {
    let limited = llm.rate_limit_system_with.lock().unwrap().clone();
    if limited.is_some_and(|marker| {
        body["messages"].as_array().is_some_and(|messages| {
            messages.iter().any(|message| {
                matches!(message["role"].as_str(), Some("system" | "developer"))
                    && message["content"]
                        .as_str()
                        .is_some_and(|content| content.contains(&marker))
            })
        })
    }) {
        return (StatusCode::TOO_MANY_REQUESTS, "slow down").into_response();
    }
    let fail = llm.fail_next_reply.clone();
    let reply = recorded_reply(llm, body).await;
    if fail.swap(false, Ordering::AcqRel) {
        return (StatusCode::INTERNAL_SERVER_ERROR, "provider failed").into_response();
    }
    reply.into_response()
}

async fn recorded_reply(llm: Llm, body: Value) -> String {
    llm.requests.lock().unwrap().push(body.clone());
    let messages = body["messages"].as_array().cloned().unwrap_or_default();

    let barrier = llm
        .pause_request
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|(marker, barrier)| {
            (messages
                .iter()
                .any(|message| message.to_string().contains(marker))
                && (barrier.hold_all.load(Ordering::SeqCst)
                    || !barrier.consumed.swap(true, Ordering::AcqRel)))
            .then(|| barrier.clone())
        });
    if let Some(barrier) = barrier {
        barrier.matching.fetch_add(1, Ordering::SeqCst);
        barrier.started.notify_waiters();
        barrier.wait_until_released().await;
    }
    let responder = llm.responder.lock().unwrap().clone();
    if let Some(reply) = responder.and_then(|responder| responder(&body)) {
        return text(&reply);
    }
    if body["tools"].as_array().is_none_or(Vec::is_empty) {
        let user = body["messages"]
            .as_array()
            .and_then(|all| all.iter().rev().find(|m| m["role"] == "user"))
            .and_then(|m| m["content"].as_str())
            .and_then(|content| serde_json::from_str::<Value>(content).ok());
        return match user.filter(|request| request.get("criteria").is_some()) {
            Some(request) => {
                llm.workflow_requests.lock().unwrap().push(request.clone());
                text(&workflow_reply(&llm, &request))
            }
            None => text(
                llm.no_tools_reply
                    .lock()
                    .unwrap()
                    .as_deref()
                    .unwrap_or("[]"),
            ),
        };
    }
    let last = messages.last().cloned().unwrap_or_default();
    let content = last["content"].as_str().unwrap_or_default();
    let checkpoint_request = last["role"] == "user" && content.contains("PM_CHECKPOINT_MULTI_TOOL");
    let call: Option<Value> = if checkpoint_request {
        Some(json!({"calls": [
            {"id": "call_project_checkpoint_write", "tool": "write", "args": {"path": "checkpoint-effect.txt", "content": "written-before-input"}},
            {"id": "call_project_checkpoint_input", "tool": "request_user_input", "args": {"kind": "question", "prompt": "Confirm the change", "name": "approved", "type": "text", "required": true}}
        ]}))
    } else {
        next_step(&messages).or_else(|| {
            (last["role"] == "user")
                .then(|| json_in(&last))
                .flatten()
                .filter(|request| request.get("steps").is_none())
        })
    };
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
                        "id": call["id"].as_str().map(str::to_owned).or_else(|| fixed_id.clone()).unwrap_or_else(|| format!("call_{}", uuid::Uuid::new_v4().simple())),
                        "type": "function",
                        "function": {"name": call["tool"], "arguments": call["args"].to_string()},
                    })
                })
                .collect();
            json!({"choices": [{"index": 0, "delta": {"tool_calls": tool_calls},
                                "finish_reason": "tool_calls"}]})
        }
        None => {
            let user = messages
                .iter()
                .rev()
                .find(|message| message["role"] == "user")
                .and_then(|message| message["content"].as_str())
                .unwrap_or_default();
            let reply = llm
                .final_replies
                .lock()
                .unwrap()
                .get(user)
                .cloned()
                .unwrap_or_else(|| "done".into());
            json!({"choices": [{"index": 0, "delta": {"content": reply}, "finish_reason": "stop"}]})
        }
    };
    let usage = json!({"choices": [], "usage": {
        "prompt_tokens": 12,
        "completion_tokens": 3,
        "total_tokens": 15
    }});
    format!("data: {chunk}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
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

/// The recorded LLM, served on a loopback port.
pub async fn serve_llm() -> (Llm, OwnedServer) {
    let llm = Llm::default();
    let server = OwnedServer::start(
        Router::new()
            .merge(crate::support::responses_mock::routes(post(recorded_llm)))
            .with_state(llm.clone()),
    )
    .await;
    (llm, server)
}

pub struct ToolHarness {
    pub api: Signed,
    pub requests: Requests,
    pub llm: Llm,
    pub state: rushdino_server::AppState,
    app_server: OwnedServer,
    llm_server: OwnedServer,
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
        let (recorded, llm_server) = serve_llm().await;
        let requests = recorded.requests.clone();
        rushdino_common::init::ensure_rushdino_dir_at(home).expect("home");
        let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
        config.profiles = vec![ProviderProfile {
            id: "recorded".to_owned(),
            name: "recorded".to_owned(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::ApiKey,
            base_url: Some(format!("{}/v1", llm_server.base)),
        }];
        config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
            profile_id: "recorded".to_owned(),
            model: "gpt-6.1-terra".to_owned(),
        });
        config.agent.acknowledge_tool_work = false;
        configure(&mut config);
        let mut secrets = CredentialsConfig {
            api_secret: Some(SECRET.to_owned()),
            ..Default::default()
        };
        secrets.profiles.insert(
            "recorded".to_owned(),
            rushdino_common::config::ProfileSecrets {
                api_key: Some("recorded-test-key".to_owned()),
                ..Default::default()
            },
        );
        credentials(&mut secrets);
        let (app, state) = super::build_configured_test_app(home, config, secrets).await;
        let app_server = OwnedServer::start(app).await;
        Self {
            api: Signed::new(app_server.base.clone(), SECRET),
            requests,
            llm: recorded,
            state,
            app_server,
            llm_server,
        }
    }

    pub async fn stop(mut self) {
        if let Some(engine) = self.state.engine_opt() {
            engine.stop_background_work().await;
        }
        self.llm.release_paused_request();
        self.app_server.stop().await;
        self.llm_server.stop().await;
    }

    pub async fn tool(&self, project_session: &str, tool: &str, args: Value) -> String {
        self.tool_request(project_session, tool, args).await.0
    }

    pub async fn tool_request(
        &self,
        project_session: &str,
        tool: &str,
        args: Value,
    ) -> (String, Value) {
        let request = self
            .turn(project_session, json!({"tool": tool, "args": args}))
            .await;
        let result = request["messages"]
            .as_array()
            .expect("tool request messages")
            .iter()
            .rev()
            .find(|message| message["role"] == "tool")
            .and_then(|message| message["content"].as_str())
            .expect("tool result from this run")
            .to_owned();
        (result, request)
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

    async fn turn(&self, project_session: &str, message: Value) -> Value {
        let message = message.to_string();
        let project_id: Option<String> = if project_session == "desktop" {
            None
        } else if let Some(project_id) = project_session.strip_prefix("project-main-") {
            sqlx::query_scalar("SELECT id FROM projects WHERE id = ?")
                .bind(project_id)
                .fetch_optional(self.state.pool().as_ref())
                .await
                .expect("resolve Project coordinator owner")
        } else {
            sqlx::query_scalar("SELECT project_id FROM conversations WHERE id = ?")
                .bind(project_session)
                .fetch_optional(self.state.pool().as_ref())
                .await
                .expect("resolve Project conversation owner")
        };
        assert!(
            project_session == "desktop" || project_id.is_some(),
            "unknown Project conversation {project_session}"
        );
        let request_start = self.requests.lock().unwrap().len();
        let mut payload = json!({"message": message, "conversationId": "desktop"});
        if let Some(project_id) = project_id {
            payload["projectId"] = json!(project_id);
        }
        let (status, run) = self
            .api
            .call(Method::POST, "/api/runs", Some(payload))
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
        let requests = self.requests.lock().unwrap();
        let request = requests[request_start..]
            .iter()
            .rev()
            .find(|request| {
                let Some(all) = request["messages"].as_array() else {
                    return false;
                };
                all.iter()
                    .rfind(|entry| entry["role"] == "user")
                    .is_some_and(|entry| entry["content"] == message)
                    && all.last().is_some_and(|entry| entry["role"] == "tool")
            })
            .expect("provider request with the current tool result")
            .clone();
        request
    }

    /// Waits up to 10 seconds for message `id` in `conversation`, waking the
    /// dispatcher on each poll so delivery does not wait for its heartbeat.
    pub async fn message_in(&self, conversation: &str, id: &str) -> Value {
        let found = super::project_evidence::wait_for_messages(
            &self.api,
            conversation,
            &[id.to_owned()],
            || {
                if let Some(engine) = self.state.engine_opt() {
                    engine.project_requests.notify.notify_one();
                }
            },
        )
        .await;
        found["messages"]
            .as_array()
            .and_then(|all| all.iter().find(|m| m["id"] == id).cloned())
            .expect("the awaited message")
    }

    /// Returns the Project ID and its isolated Main coordinator session ID.
    /// The Documents a Knowledge search (`rushdino knowledge search`) finds from `conversation`:
    /// its Project's own when it is a Project Main conversation, else every Project's. Returns
    /// `{"hits": [...]}`, each hit with its `projectName`, and the raw result as `knowledge`.
    pub async fn library_search(&self, conversation: &str, args: Value) -> String {
        let mut body = json!({"args": args});
        if let Some(project) = conversation.strip_prefix("project-main-") {
            body["projectId"] = json!(project);
        }
        let (status, knowledge) = self
            .api
            .call(
                reqwest::Method::POST,
                "/api/agent-tools/knowledge",
                Some(body),
            )
            .await;
        if !status.is_success() {
            return knowledge.to_string();
        }
        let layers: Vec<Value> = match knowledge.get("project") {
            Some(layer) => vec![layer.clone()],
            None => knowledge["projects"]
                .as_array()
                .cloned()
                .unwrap_or_default(),
        };
        let hits: Vec<Value> = layers
            .iter()
            .flat_map(|layer| {
                layer["documents"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|mut hit| {
                        hit["projectName"] = layer["name"].clone();
                        hit
                    })
            })
            .collect();
        json!({"hits": hits, "knowledge": knowledge}).to_string()
    }

    pub async fn create_project(&self, name: &str) -> (String, String) {
        let project = self.api.post("/api/projects", json!({"name": name})).await;
        let project_id = project["id"].as_str().expect("project id").to_owned();
        let main_session_id = format!("project-main-{project_id}");
        (project_id, main_session_id)
    }
}
