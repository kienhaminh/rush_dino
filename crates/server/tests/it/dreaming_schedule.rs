//! The scheduler dreams one scope at a time: every due Project dream finishes, in Project
//! order, before the next starts, and the global dream starts after the last of them
//! (ADR 0035, #318).
//!
//! Failure scenarios this E2E guards:
//! - the scheduler starts every due dream at once, so dreams overlap and the global dream
//!   misses what the Project dreams of that night raise;
//! - the global dream starts before a Project dream;
//! - a due scope is not dreamed by the scheduler.
//!
//! The harness serves the app in-process and drives each scheduler pass through
//! [`rushdino_server::run_due_dreams_for_tests`] so the test never waits on the production
//! 60-second overnight tick. Writes `$CARGO_TARGET_TMPDIR/dreaming_schedule.json`.
use std::{path::Path, time::Duration};

use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use chrono::{DateTime, Timelike, Utc};
use reqwest::Method;
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Map, Value};

use crate::support::{
    dreaming::{noul, Jev},
    server::wait_until,
    signed::{OwnedServer, Signed},
    tool_llm::{serve_llm, Llm},
};

const SECRET: &str = "dreaming-operator-secret";
const JEV_KEY: &str = "dreaming-jev-key";

/// How long Jev takes to judge a follow-up, so each dream visibly lasts.
const JUDGING: Duration = Duration::from_millis(50);

struct ScheduleEnv {
    api: Signed,
    llm: Llm,
    jev: Jev,
    state: rushdino_server::AppState,
    booted: DateTime<Utc>,
    _app: OwnedServer,
    _llm: OwnedServer,
    _jev: OwnedServer,
}

async fn jev_handler(State(jev): State<Jev>, Json(request): Json<Value>) -> Response {
    // Reuse DreamEnv's Jev wiring by delegating to the same shape as support::dreaming.
    jev.requests.lock().unwrap().push(request.clone());
    if jev.down.load(std::sync::atomic::Ordering::SeqCst) {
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

impl ScheduleEnv {
    async fn start(home: &Path) -> Self {
        let (llm, llm_server) = serve_llm().await;
        let jev = Jev::default();
        let jev_server = OwnedServer::start(
            Router::new()
                .route("/jev", post(jev_handler))
                .with_state(jev.clone()),
        )
        .await;
        rushdino_common::init::ensure_rushdino_dir_at(home).expect("home");
        let hour = chrono::Local::now().hour();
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
            model: "recorded".to_owned(),
        });
        config.knowledge_graph.enabled = false;
        config.agent.jev = true;
        // Enable only after scopes are seeded (see the test body).
        config.dreaming.scheduled = false;
        config.dreaming.idle_minutes = 0;
        config.dreaming.window_start_hour = hour;
        config.dreaming.window_end_hour = (hour + 2) % 24;
        let port = crate::support::free_port();
        config.host = "127.0.0.1".to_owned();
        config.port = port;
        let mut credentials = CredentialsConfig {
            api_secret: Some(SECRET.to_owned()),
            typesafe_api_key: Some(JEV_KEY.to_owned()),
            ..Default::default()
        };
        credentials.profiles.insert(
            "recorded".to_owned(),
            rushdino_common::config::ProfileSecrets {
                api_key: Some("recorded-test-key".to_owned()),
                ..Default::default()
            },
        );
        // Existing production hook for Jev's base URL (not a test-only rate-limit switch).
        let jev_endpoint = format!("{}/jev", jev_server.base);
        std::env::set_var("TYPESAFE_ENDPOINT", &jev_endpoint);
        let booted = Utc::now();
        let (app, state) =
            crate::support::build_configured_test_app(home, config, credentials).await;
        std::env::remove_var("TYPESAFE_ENDPOINT");
        let app_server = OwnedServer::start(app).await;
        Self {
            api: Signed::new(app_server.base.clone(), SECRET),
            llm,
            jev,
            state,
            booted,
            _app: app_server,
            _llm: llm_server,
            _jev: jev_server,
        }
    }

    async fn create_project(&self, name: &str) -> String {
        let project = self.api.post("/api/projects", json!({"name": name})).await;
        project["id"].as_str().expect("project id").to_owned()
    }

    async fn say(&self, message: &str, reply: &str) {
        self.llm
            .final_replies
            .lock()
            .unwrap()
            .insert(message.to_owned(), reply.to_owned());
        let _ = self.api.turn("desktop", message).await;
        // The server limits WebSocket connects per second.
        tokio::time::sleep(Duration::from_millis(1100)).await;
    }

    async fn say_to(&self, project: &str, message: &str, reply: &str) {
        self.llm
            .final_replies
            .lock()
            .unwrap()
            .insert(message.to_owned(), reply.to_owned());
        let (status, run) = self
            .api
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
                .api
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
        crate::support::project_evidence::wait_for_project_results(&self.api, &[id]).await;
    }

    async fn scheduled(&self, scope: &str) -> Vec<Value> {
        let listed = self.api.get(&format!("/api/dreams?scope={scope}")).await;
        let mut runs: Vec<Value> = listed["runs"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|run| run["trigger"] == "schedule")
            .collect();
        runs.reverse();
        runs
    }

    async fn tick(&self) {
        rushdino_server::run_due_dreams_for_tests(&self.state, self.booted)
            .await
            .expect("scheduler pass");
    }
}

fn at(run: &Value, field: &str) -> DateTime<chrono::FixedOffset> {
    DateTime::parse_from_rfc3339(run[field].as_str().unwrap_or_default())
        .unwrap_or_else(|_| panic!("{field} of {run}"))
}

#[tokio::test]
async fn scheduled_dreams_run_one_at_a_time_projects_first() {
    let home = tempfile::tempdir().expect("temp home");
    let env = ScheduleEnv::start(home.path()).await;
    env.jev.answer_with(|name, _, _| {
        (name == "feedback").then(|| {
            std::thread::sleep(JUDGING);
            noul(0.05)
        })
    });
    let alpha = env.create_project("alpha").await;
    let beta = env.create_project("beta").await;
    for message in ["Hello", "Actually, keep it short."] {
        env.say(message, "Sure.").await;
        env.say_to(&alpha, message, "Sure.").await;
        env.say_to(&beta, message, "Sure.").await;
    }

    let (status, config) = env
        .api
        .call(
            Method::PATCH,
            "/api/config",
            Some(json!({"dreaming": {"scheduled": true}})),
        )
        .await;
    assert!(status.is_success(), "{config}");

    wait_until("the scheduled global dream to finish", || async {
        env.tick().await;
        let global = env.scheduled("global").await;
        global
            .first()
            .is_some_and(|run| run["status"] != "running")
            .then_some(())
    })
    .await;

    let mut order = Vec::new();
    for scope in [alpha.as_str(), beta.as_str(), "global"] {
        let runs = env.scheduled(scope).await;
        assert_eq!(runs.len(), 1, "one scheduled dream of {scope}: {runs:#?}");
        order.push(runs[0].clone());
    }
    assert_eq!(order.len(), 3, "the scheduler dreamed every scope");
    for run in &order {
        assert_eq!(run["status"], "completed", "{run}");
    }
    for pair in order.windows(2) {
        assert!(
            at(&pair[1], "startedAt") >= at(&pair[0], "finishedAt"),
            "{} started before {} finished: {pair:#?}",
            pair[1]["scope"],
            pair[0]["scope"]
        );
    }
    crate::support::server::write_artifact("dreaming_schedule.json", &json!({"dreams": order}));
}
