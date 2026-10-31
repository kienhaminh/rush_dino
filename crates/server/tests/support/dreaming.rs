//! A `rushdino-server` child process wired to the recorded LLM and a scripted Jev, with helpers
//! to trigger a dream and wait for it (ADR 0035).
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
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
use serde_json::{json, Map, Value};

use super::{
    server::{start_server_with_env, wait_until, ServerProcess},
    signed::{OwnedServer, Signed},
    tool_llm::{serve_llm, Llm, Responder},
};

const SECRET: &str = "dreaming-operator-secret";
const JEV_KEY: &str = "dreaming-jev-key";

/// Answers one Jev question (its name, its spec and the request state) with `{"type", ...}`,
/// or `None` for the default: an unlikely Noul, or the `none` choice (else the first one).
pub type JevAnswer = Arc<dyn Fn(&str, &Value, &Value) -> Option<Value> + Send + Sync>;

#[derive(Clone, Default)]
pub struct Jev {
    pub requests: Arc<Mutex<Vec<Value>>>,
    pub answer: Arc<Mutex<Option<JevAnswer>>>,
    /// While set, every request fails with HTTP 503.
    pub down: Arc<AtomicBool>,
}

impl Jev {
    pub fn answer_with(
        &self,
        answer: impl Fn(&str, &Value, &Value) -> Option<Value> + Send + Sync + 'static,
    ) {
        *self.answer.lock().unwrap() = Some(Arc::new(answer));
    }
}

async fn jev(State(jev): State<Jev>, Json(request): Json<Value>) -> Response {
    jev.requests.lock().unwrap().push(request.clone());
    if jev.down.load(Ordering::SeqCst) {
        return (StatusCode::SERVICE_UNAVAILABLE, "down").into_response();
    }
    let answer = jev.answer.lock().unwrap().clone();
    let mut answers = Map::new();
    for (name, spec) in request["questions"].as_object().into_iter().flatten() {
        let scripted = answer
            .as_ref()
            .and_then(|answer| answer(name, spec, &request["state"]));
        let value = scripted.unwrap_or_else(|| {
            if spec["type"] == "choice" {
                let criteria = spec["criteria"].as_object();
                let choice = match criteria {
                    Some(criteria) if !criteria.contains_key("none") => {
                        criteria.keys().next().cloned().unwrap_or_default()
                    }
                    _ => "none".to_owned(),
                };
                json!({"type": "choice", "choice": choice})
            } else {
                json!({"type": "noul", "noul": 0.05})
            }
        });
        answers.insert(name.clone(), value);
    }
    Json(json!({"model": "jev-latest", "answers": answers,
        "usage": {"input_tokens": 10, "output_tokens": 1}}))
    .into_response()
}

pub fn noul(chance: f64) -> Value {
    json!({"type": "noul", "noul": chance})
}

pub struct DreamEnv {
    pub server: ServerProcess,
    pub llm: Llm,
    pub jev: Jev,
    port: u16,
    jev_endpoint: String,
    _llm_server: OwnedServer,
    _jev_server: OwnedServer,
}

impl DreamEnv {
    /// `configure` adjusts the config after the recorded provider is set.
    pub async fn start(home: &Path, configure: impl FnOnce(&mut AppConfig)) -> Self {
        let (llm, llm_server) = serve_llm().await;
        let jev = Jev::default();
        let jev_server = OwnedServer::start(
            Router::new()
                .route("/jev", post(self::jev))
                .with_state(jev.clone()),
        )
        .await;
        rushdino_common::init::ensure_rushdino_dir_at(home).expect("home");
        let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("config");
        config.profiles = vec![ProviderProfile {
            id: "recorded".to_owned(),
            name: "recorded".to_owned(),
            provider_kind: Provider::Ollama,
            auth_method: AuthMethod::None,
            base_url: Some(llm_server.base.clone()),
        }];
        config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
            profile_id: "recorded".to_owned(),
            model: "recorded".to_owned(),
        });
        config.security.hmac_auth_enabled = true;
        config.knowledge_graph.enabled = false;
        // Tests start every dream; a run inside the overnight window must not start its own.
        config.agent.jev = true;
        config.agent.tool_scope = rushdino_common::config::ToolScope::Full;
        config.dreaming.scheduled = false;
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .expect("free port")
            .local_addr()
            .expect("addr")
            .port();
        config.host = "127.0.0.1".to_owned();
        config.port = port;
        configure(&mut config);
        config
            .save_to_path(&home.join("config.toml"))
            .expect("save config");
        CredentialsConfig {
            api_secret: Some(SECRET.to_owned()),
            typesafe_api_key: Some(JEV_KEY.to_owned()),
            ..Default::default()
        }
        .save_to_path(&home.join("credentials.toml"))
        .expect("save credentials");
        let jev_endpoint = format!("{}/jev", jev_server.base);
        let server =
            start_server_with_env(home, port, SECRET, &[("TYPESAFE_ENDPOINT", &jev_endpoint)])
                .await;
        Self {
            server,
            llm,
            jev,
            port,
            jev_endpoint,
            _llm_server: llm_server,
            _jev_server: jev_server,
        }
    }

    pub fn api(&self) -> &Signed {
        &self.server.api
    }

    pub fn respond_with(
        &self,
        responder: impl Fn(&Value) -> Option<String> + Send + Sync + 'static,
    ) {
        let responder: Responder = Arc::new(responder);
        *self.llm.responder.lock().unwrap() = Some(responder);
    }

    /// Triggers a global dream and returns the finished run.
    pub async fn dream(&self) -> Value {
        self.dream_of("global").await
    }

    /// Triggers a dream of `scope` (`global` or a Project id) and returns the finished run.
    pub async fn dream_of(&self, scope: &str) -> Value {
        let started = self
            .api()
            .post("/api/dreams", json!({"scope": scope}))
            .await;
        let id = started["run"]["id"]
            .as_str()
            .unwrap_or_else(|| panic!("dream of {scope}: {started}"))
            .to_owned();
        finished(self.api(), &id).await
    }

    /// Creates a Project named `name`; returns its id.
    pub async fn create_project(&self, name: &str) -> String {
        let project = self
            .api()
            .post("/api/projects", json!({"name": name}))
            .await;
        project["id"].as_str().expect("project id").to_owned()
    }

    /// Sends `message` from Main to `project`, whose Main session replies `reply`, and waits
    /// until Main has the Project's result.
    pub async fn say_to(&self, project: &str, message: &str, reply: &str) {
        self.llm
            .final_replies
            .lock()
            .unwrap()
            .insert(message.to_owned(), reply.to_owned());
        let (status, run) = self
            .api()
            .call(
                Method::POST,
                "/api/runs",
                Some(json!({"message": message, "conversationId": "desktop",
                    "projectId": project})),
            )
            .await;
        assert!(status.is_success(), "{run}");
        let id = run["id"].as_str().expect("run id").to_owned();
        wait_until("the Project run to end", || async {
            let waited = self
                .api()
                .get(&format!(
                    "/api/runs/{id}/wait?timeoutMs=200&requireTerminal=true"
                ))
                .await;
            matches!(
                waited["state"].as_str(),
                Some("completed" | "failed" | "aborted")
            )
            .then_some(())
        })
        .await;
        super::project_evidence::wait_for_project_results(self.api(), &[id]).await;
    }

    /// Main hands `task` to `project` through its project tool, as it does for work the user
    /// asked of Main, and waits for the Project's result.
    pub async fn hand_off(&self, project: &str, task: &str) {
        let call = json!({"tool": "project",
            "args": {"action": "dispatch", "project_id": project, "task": task}})
        .to_string();
        self.say(&call, "Handed off.").await;
        let main = self.api().get("/api/conversations/desktop").await;
        let run = main["messages"]
            .as_array()
            .expect("Main messages")
            .iter()
            .rev()
            .filter(|message| message["role"] == "tool")
            .find_map(|message| {
                let output: Value = serde_json::from_str(message["content"].as_str()?).ok()?;
                output["runId"].as_str().map(str::to_owned)
            })
            .unwrap_or_else(|| panic!("Main dispatched no Project run: {main}"));
        let waited = self
            .api()
            .get(&format!(
                "/api/runs/{run}/wait?timeoutMs=10000&requireTerminal=true"
            ))
            .await;
        assert_eq!(waited["state"], "completed", "{waited}");
        super::project_evidence::wait_for_project_results(self.api(), &[run]).await;
    }

    /// A Main turn whose reply is `reply`; returns the saved reply.
    pub async fn say(&self, message: &str, reply: &str) -> Value {
        self.say_in("desktop", message, reply).await
    }

    /// A Main turn in `conversation` whose reply is `reply`; returns the saved reply.
    pub async fn say_in(&self, conversation: &str, message: &str, reply: &str) -> Value {
        self.llm
            .final_replies
            .lock()
            .unwrap()
            .insert(message.to_owned(), reply.to_owned());
        let answer = self.api().turn(conversation, message).await;
        // The server limits WebSocket connects per second.
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
        answer
    }

    /// Kills the server mid-work, as a crash would, and starts it again on the same home.
    pub async fn restart(&mut self, home: &Path) {
        self.server.crash().await;
        self.server = start_server_with_env(
            home,
            self.port,
            SECRET,
            &[("TYPESAFE_ENDPOINT", &self.jev_endpoint)],
        )
        .await;
    }

    /// The Observations `dream` extracted, oldest first.
    pub async fn observations(&self, dream: &Value) -> Vec<Value> {
        let id = dream["id"].as_str().expect("dream id");
        self.api()
            .get(&format!("/api/dreams/{id}/observations"))
            .await["observations"]
            .as_array()
            .cloned()
            .unwrap_or_else(|| panic!("observations of {dream}"))
    }

    /// The global journal of dream changes, newest first.
    pub async fn journal(&self) -> Value {
        self.journal_of("global").await
    }

    /// The journal of `scope`, newest first.
    pub async fn journal_of(&self, scope: &str) -> Value {
        self.api()
            .get(&format!("/api/dreams/journal?scope={scope}"))
            .await
    }

    /// The global derived records.
    pub async fn records(&self) -> Vec<Value> {
        self.records_of("global").await
    }

    /// The derived records of `scope`.
    pub async fn records_of(&self, scope: &str) -> Vec<Value> {
        self.api()
            .get(&format!("/api/dreams/records?scope={scope}"))
            .await["records"]
            .as_array()
            .cloned()
            .expect("records")
    }

    /// Approves `change` against the version it was proposed on; returns the change.
    pub async fn approve(&self, change: &Value) -> Value {
        let id = change["id"].as_str().expect("change id");
        let (status, approved) = self
            .api()
            .call(
                Method::POST,
                &format!("/api/dreams/journal/{id}/approve"),
                Some(json!({"expectedVersion": change["baseVersion"]})),
            )
            .await;
        assert!(status.is_success(), "{approved}");
        approved
    }

    /// Starts a Main run on `message` and answers each question it asks with `decision`,
    /// until the run ends.
    pub async fn run_answering(&self, message: Value, decision: &str) {
        let (status, run) = self
            .api()
            .call(
                Method::POST,
                "/api/runs",
                Some(json!({"message": message.to_string(), "conversationId": "desktop"})),
            )
            .await;
        assert!(status.is_success(), "{run}");
        let run = run["id"].as_str().expect("run id").to_owned();
        wait_until("the run to end", || async {
            let pending = self.api().get("/api/input-requests").await;
            if let Some(card) = pending["items"].as_array().and_then(|items| items.first()) {
                let id = card["requestId"].as_str().expect("request id");
                self.api()
                    .post(
                        &format!("/api/input-requests/{id}"),
                        json!({"status": "submitted", "values": {"decision": decision}}),
                    )
                    .await;
                return None;
            }
            let waited = self
                .api()
                .get(&format!(
                    "/api/runs/{run}/wait?timeoutMs=200&requireTerminal=true"
                ))
                .await;
            matches!(
                waited["state"].as_str(),
                Some("completed" | "failed" | "aborted")
            )
            .then_some(())
        })
        .await;
    }

    pub async fn kill_switch(&self, engaged: bool) {
        self.api()
            .post("/api/system/kill-switch", json!({"engaged": engaged}))
            .await;
    }
}

/// Waits until dream `id` stops running and returns it.
pub async fn finished(api: &Signed, id: &str) -> Value {
    wait_until("the dream to finish", || async {
        let run = api.get(&format!("/api/dreams/{id}")).await;
        (run["status"] != "running").then_some(run)
    })
    .await
}

/// The text of every message in a provider request, joined.
pub fn request_text(body: &Value) -> String {
    body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .map(super::text_of)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The `[label] text` lines of a dream's extraction prompt, in order.
pub fn labeled_lines(body: &Value) -> Vec<(String, String)> {
    request_text(body)
        .lines()
        .filter_map(|line| {
            let rest = line.strip_prefix('[')?;
            let (label, text) = rest.split_once("] ")?;
            (!label.contains(':')).then(|| (label.to_owned(), text.to_owned()))
        })
        .collect()
}

/// The label of the first line of a dream's extraction prompt containing `needle`.
pub fn label_of(body: &Value, needle: &str) -> Option<String> {
    labeled_lines(body)
        .into_iter()
        .find(|(_, text)| text.contains(needle))
        .map(|(label, _)| label)
}

/// Whether `body` is a dream's model call of `stage` (its prompt carries `[dreaming:<stage>]`).
pub fn is_stage(body: &Value, stage: &str) -> bool {
    request_text(body).contains(&format!("[dreaming:{stage}]"))
}
