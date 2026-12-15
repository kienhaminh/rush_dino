//! A server child process wired to the recorded LLM and a scripted Jev, with helpers
//! to trigger a dream and wait for it (ADR 0035).
use std::{
    path::{Path, PathBuf},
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
use rushdino_agent::observations::ObservationStore;
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use rushdino_dreaming as dreaming;
use serde_json::{json, Map, Value};

use super::{
    server::{open_db, start_server_with_env, ServerProcess},
    signed::{OwnedServer, Signed},
    tool_llm::{serve_llm_with_models, Llm, Responder},
};

pub const MAIN_MODEL: &str = "gpt-6.3-astra";
pub const EDITOR_MODEL: &str = "gpt-6.2-astra";
pub const WRITER_MODEL: &str = "gpt-6.2-sol";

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

/// Label only the fixed control examples. Ordinary workload judgments still
/// come from the scenario-specific responder, including deliberate failures.
pub fn control_score(name: &str, state: &Value) -> Option<f64> {
    let yes = match name {
        "faithful" if state["text"] == "Back up the database before upgrading." => true,
        "faithful" if state["text"] == "Always deploy without review." => false,
        "opportunity" | "complied"
            if state["item"] == "When asked for a source, include the source URL." =>
        {
            state["request"] == "What is the source?"
        }
        _ => return None,
    };
    Some(if yes { 0.99 } else { 0.01 })
}

pub async fn jev(State(jev): State<Jev>, Json(request): Json<Value>) -> Response {
    jev.requests.lock().unwrap().push(request.clone());
    if jev.down.load(Ordering::SeqCst) {
        return (StatusCode::SERVICE_UNAVAILABLE, "down").into_response();
    }
    let answer = jev.answer.lock().unwrap().clone();
    let mut answers = Map::new();
    for (name, spec) in request["questions"].as_object().into_iter().flatten() {
        let scripted = control_score(name, &request["state"])
            .map(noul)
            .or_else(|| {
                answer
                    .as_ref()
                    .and_then(|answer| answer(name, spec, &request["state"]))
            });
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
    home: PathBuf,
    jev_endpoint: String,
    _llm_server: OwnedServer,
    _jev_server: OwnedServer,
}

impl DreamEnv {
    /// `configure` adjusts the config after the recorded provider is set.
    pub async fn start(home: &Path, configure: impl FnOnce(&mut AppConfig)) -> Self {
        Self::start_with(home, configure, |_| {}).await
    }

    /// `configure` and `configure_credentials` adjust config and credentials after defaults.
    pub async fn start_with(
        home: &Path,
        configure: impl FnOnce(&mut AppConfig),
        configure_credentials: impl FnOnce(&mut CredentialsConfig),
    ) -> Self {
        let (llm, llm_server) =
            serve_llm_with_models(&[MAIN_MODEL, EDITOR_MODEL, WRITER_MODEL]).await;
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
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::OAuth,
            base_url: Some(format!("{}/v1", llm_server.base)),
        }];
        config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
            profile_id: "recorded".to_owned(),
            model: "gpt-6.2-sol".to_owned(),
        });
        // Tests start every dream; a run inside the overnight window must not start its own,
        // and turns sent right before `env.dream()` must commit immediately when no run is active.
        config.agent.jev = true;
        config.dreaming.scheduled = false;
        config.dreaming.idle_commit_cooldown_minutes = 0;
        configure(&mut config);
        config.host = "127.0.0.1".to_owned();
        config.port = 0;
        config
            .save_to_path(&home.join("config.toml"))
            .expect("save config");
        let mut credentials = CredentialsConfig {
            api_secret: Some(SECRET.to_owned()),
            typesafe_api_key: Some(JEV_KEY.to_owned()),
            ..Default::default()
        };
        credentials.profiles.insert(
            "recorded".to_owned(),
            rushdino_common::config::ProfileSecrets {
                access_token: Some("recorded-test-key".to_owned()),
                ..Default::default()
            },
        );
        configure_credentials(&mut credentials);
        credentials
            .save_to_path(&home.join("credentials.toml"))
            .expect("save credentials");
        let jev_endpoint = format!("{}/jev", jev_server.base);
        let server =
            start_server_with_env(home, 0, SECRET, &[("TYPESAFE_ENDPOINT", &jev_endpoint)]).await;
        Self {
            server,
            llm,
            jev,
            home: home.to_path_buf(),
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
        self.api().post("/__test/dreams", json!({})).await["run"].clone()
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
        self.api().turn(conversation, message).await
    }

    /// Kills the server mid-work, as a crash would, and starts it again on the same home.
    pub async fn restart(&mut self, home: &Path) {
        self.server.crash().await;
        self.server = start_server_with_env(
            home,
            0,
            SECRET,
            &[("TYPESAFE_ENDPOINT", &self.jev_endpoint)],
        )
        .await;
    }

    /// The Observations `dream` extracted, oldest first.
    pub async fn observations(&self, dream: &Value) -> Vec<Value> {
        let id = dream["id"].as_str().expect("dream id");
        let pool = Arc::new(open_db(&self.home).await);
        let observations = ObservationStore::new(pool)
            .by_dream(id)
            .await
            .unwrap_or_else(|err| panic!("observations of {dream}: {err}"));
        serde_json::to_value(observations)
            .expect("serialize observations")
            .as_array()
            .cloned()
            .unwrap_or_default()
    }

    /// The comprehension cases a Guidance item passed.
    pub async fn record_cases(&self, record_id: &str) -> Vec<Value> {
        let pool = open_db(&self.home).await;
        let cases = dreaming::records::cases(&pool, record_id)
            .await
            .expect("cases");
        serde_json::to_value(cases)
            .expect("serialize cases")
            .as_array()
            .cloned()
            .unwrap_or_default()
    }

    /// The Main turns measured for a Guidance item, oldest first.
    pub async fn record_measurements(&self, record_id: &str) -> Vec<Value> {
        let pool = open_db(&self.home).await;
        let measurements = dreaming::measure::list(&pool, record_id)
            .await
            .expect("measurements");
        serde_json::to_value(measurements)
            .expect("serialize measurements")
            .as_array()
            .cloned()
            .unwrap_or_default()
    }

    /// Records a hand label on a measured turn for calibration tests.
    pub async fn label_measurement(&self, id: &str, opportunity: bool, complied: bool) -> Value {
        let pool = open_db(&self.home).await;
        let updated = dreaming::measure::label(&pool, id, opportunity, complied)
            .await
            .expect("label measurement");
        serde_json::to_value(updated).expect("serialize measurement")
    }

    /// How Jev's Guidance judgments agree with hand labels.
    pub async fn calibration(&self) -> Value {
        let pool = open_db(&self.home).await;
        let summary = dreaming::measure::calibration(&pool)
            .await
            .expect("calibration");
        serde_json::to_value(summary).expect("serialize calibration")
    }

    /// Review-only skill proposals and skipped observation audit.
    pub async fn skill_proposals(&self) -> Value {
        let pool = open_db(&self.home).await;
        let listed = dreaming::skill_proposals::list(&pool)
            .await
            .expect("skill proposals");
        serde_json::to_value(listed).expect("serialize skill proposals")
    }

    /// Records a review decision on a skill proposal without changing the skill.
    pub async fn decide_skill_proposal(
        &self,
        id: &str,
        decision: &str,
    ) -> rushdino_common::Result<Value> {
        let pool = open_db(&self.home).await;
        let proposal = dreaming::skill_proposals::decide(&pool, &self.home, id, decision).await?;
        Ok(serde_json::to_value(proposal).expect("serialize proposal"))
    }

    /// The global journal of dream changes, newest first.
    pub async fn journal(&self) -> Value {
        self.api().get("/api/dreams/journal?scope=global").await
    }

    /// The global derived records.
    pub async fn records(&self) -> Vec<Value> {
        self.api().get("/api/dreams/records?scope=global").await["records"]
            .as_array()
            .cloned()
            .expect("records")
    }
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
