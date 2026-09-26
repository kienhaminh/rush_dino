//! Kill switch and auto-pause, end to end over HMAC-signed HTTP against a mock
//! provider. Engaging the switch pauses the executing Plan with `kill_switch`,
//! drops the in-flight provider call, keeps cron from firing and leaves
//! interactive turns answering; releasing resumes only that Plan and lets the
//! due cron job fire. Engaging in the database while the server is down after a
//! crash pauses the interrupted Plan at start, the switch survives a real
//! restart, and a release written while down resumes the Plan at start.
//! A cron job and an Agent whose provider always fails are paused after the
//! configured number of failures, and resuming resets them.
//! Each test writes a JSON artifact to `$CARGO_TARGET_TMPDIR`.
//!
//! Failure modes this guards:
//! - the in-flight provider request keeps running after the switch engages;
//! - a killed attempt fails the Plan, marks it unknown, or counts toward `maxAttempts`;
//! - release resumes a Plan the operator paused;
//! - an operator Resume succeeds while the switch is engaged;
//! - the scheduler fires or a manual cron run reaches the provider while engaged;
//! - interactive turns are refused while engaged;
//! - the switch is kept only in memory and resets on restart;
//! - a state change made while the server was down is not applied to Plans;
//! - crash recovery turns a `kill_switch` pause into `unknown`;
//! - re-enabling a cron job by update keeps its auto-pause;
//! - kill-switch blocks count as cron failures;
//! - auto-pause never triggers, triggers early, or resume keeps the counter.
use crate::support;

use std::{
    convert::Infallible,
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use axum::{
    body::{Body, Bytes},
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use rushdino_agent::safety::KillSwitch;
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use rushdino_security::auth_hmac::{canonical_message, compute_hmac};
use serde_json::{json, Value};
use tokio::net::TcpListener;

const MODEL: &str = "gpt-6-astra";
const SECRET: &str = "kill-switch-operator-secret";

#[derive(Default)]
struct Mock {
    hang: AtomicBool,
    hung: AtomicUsize,
    cancelled: AtomicUsize,
    labels: Mutex<Vec<String>>,
}

impl Mock {
    fn count(&self, label: &str) -> usize {
        self.labels
            .lock()
            .unwrap()
            .iter()
            .filter(|l| *l == label)
            .count()
    }
}

struct CancelGuard(Arc<Mock>);

impl Drop for CancelGuard {
    fn drop(&mut self) {
        self.0.cancelled.fetch_add(1, Ordering::SeqCst);
    }
}

fn text_of(message: &Value) -> String {
    match &message["content"] {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    }
}

fn plan_graph(objective: &str) -> Value {
    json!({
        "schemaVersion": 2,
        "objective": objective,
        "criteria": ["Part A is written"],
        "maxConcurrency": 1,
        "nodes": [
            {"id": "a", "capability": "agent", "instructions": "Write part A.", "dependsOn": [], "inputs": [], "outputs": ["part-a"], "timeoutSeconds": 120, "maxAttempts": 1}
        ]
    })
}

fn verification(user: &str) -> String {
    let request: Value = serde_json::from_str(user).expect("node request JSON");
    let quote = request["inputs"]["outputs"]["a"].clone();
    json!({
        "passed": true,
        "criteria": [{"criterion": "Part A is written", "passed": true, "evidence": [{"nodeId": "a", "quote": quote}]}],
        "summary": "Part A is written."
    })
    .to_string()
}

fn sse(delta: Value) -> Response {
    let usage = json!({
        "id": "x", "object": "chat.completion.chunk", "choices": [],
        "usage": {"prompt_tokens": 100, "completion_tokens": 10, "total_tokens": 110},
    });
    format!("data: {delta}\n\ndata: {usage}\n\ndata: [DONE]\n\n").into_response()
}

fn text(content: &str) -> Response {
    sse(json!({
        "id": "x", "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": content}, "finish_reason": "stop"}],
    }))
}

fn tool_call(name: &str, arguments: Value) -> Response {
    sse(json!({
        "id": "x", "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"tool_calls": [{
            "index": 0, "id": format!("call_{}", uuid::Uuid::new_v4().simple()), "type": "function",
            "function": {"name": name, "arguments": arguments.to_string()},
        }]}, "finish_reason": "tool_calls"}],
    }))
}

/// Streams SSE comments until the client disconnects; the guard records the drop.
fn hanging(mock: Arc<Mock>) -> Response {
    mock.hung.fetch_add(1, Ordering::SeqCst);
    let stream = futures::stream::unfold(CancelGuard(mock), |guard| async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        Some((
            Ok::<_, Infallible>(Bytes::from_static(b": waiting\n\n")),
            guard,
        ))
    });
    Response::builder()
        .header("content-type", "text/event-stream")
        .body(Body::from_stream(stream))
        .unwrap()
}

async fn completions(State(mock): State<Arc<Mock>>, Json(body): Json<Value>) -> Response {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let system = messages.first().map(text_of).unwrap_or_default();
    let last = messages.last().cloned().unwrap_or_default();
    let last_user = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .map(text_of)
        .unwrap_or_default();
    let (label, response) = if system.contains("isolated plan node") {
        if last_user.contains("Evaluate every success criterion") {
            ("verify", text(&verification(&last_user)))
        } else if mock.hang.load(Ordering::SeqCst) {
            ("node-hung", hanging(mock.clone()))
        } else {
            ("node", text("Part A: the opening."))
        }
    } else if last["role"] == "tool" {
        ("chat", text("Plan drafted."))
    } else if last_user.contains("draft second plan") {
        (
            "chat",
            tool_call(
                "plan",
                json!({"action": "create", "graph": plan_graph("Write a second note")}),
            ),
        )
    } else if last_user.contains("draft plan") {
        (
            "chat",
            tool_call(
                "plan",
                json!({"action": "create", "graph": plan_graph("Write a note")}),
            ),
        )
    } else if last_user.contains("cron ping") {
        ("cron", text("cron done"))
    } else {
        ("chat", text("Still here."))
    };
    mock.labels.lock().unwrap().push(label.to_owned());
    response
}

async fn always_failing(State(mock): State<Arc<Mock>>) -> Response {
    mock.labels.lock().unwrap().push("failed".to_owned());
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({"type": "error", "error": {"type": "api_error", "message": "mock outage"}})),
    )
        .into_response()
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

fn path_of(url: &str) -> String {
    let path = url.splitn(4, '/').nth(3).unwrap_or_default();
    format!("/{}", path.split('?').next().unwrap_or_default())
}

struct Api {
    client: reqwest::Client,
    base: String,
}

impl Api {
    fn new(base: String) -> Self {
        Self {
            client: reqwest::Client::new(),
            base,
        }
    }

    async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let url = format!("{}{path}", self.base);
        let bytes = body
            .as_ref()
            .map(|body| serde_json::to_vec(body).expect("serialize"))
            .unwrap_or_default();
        let mut request = self.client.request(method.clone(), &url).header(
            "authorization",
            authorization(method.as_str(), &path_of(&url), &bytes),
        );
        if body.is_some() {
            request = request
                .header("content-type", "application/json")
                .body(bytes);
        }
        let response = request.send().await.expect("request");
        let status = StatusCode::from_u16(response.status().as_u16()).expect("status");
        (status, response.json().await.unwrap_or(Value::Null))
    }

    async fn get(&self, path: &str) -> Value {
        let (status, body) = self.call(reqwest::Method::GET, path, None).await;
        assert!(status.is_success(), "GET {path}: {status} {body}");
        body
    }

    async fn post(&self, path: &str, body: Value) -> Value {
        let (status, response) = self.call(reqwest::Method::POST, path, Some(body)).await;
        assert!(status.is_success(), "POST {path}: {status} {response}");
        response
    }

    async fn chat(&self, message: &str) -> Value {
        self.post(
            "/api/chat",
            json!({"message": message, "conversation_id": "desktop"}),
        )
        .await
    }

    async fn plan(&self, id: &str) -> Value {
        self.get(&format!("/api/plans/{id}")).await
    }

    /// Creates a Plan through the `plan` tool and starts it.
    async fn start_new_plan(&self, message: &str) -> String {
        let before = self.get("/api/plans").await["items"]
            .as_array()
            .map_or(0, Vec::len);
        self.chat(message).await;
        let plans = self.get("/api/plans").await;
        let items = plans["items"].as_array().expect("plan items");
        assert_eq!(items.len(), before + 1, "{plans}");
        let plan = items[0]["planId"].as_str().expect("plan id").to_owned();
        self.post(
            &format!("/api/plans/{plan}/commands"),
            json!({"action": "start", "commandId": format!("start-{plan}"), "expectedVersion": items[0]["planVersion"]}),
        )
        .await;
        plan
    }

    async fn command(&self, plan: &str, action: &str) -> (StatusCode, Value) {
        let version = self.plan(plan).await["planVersion"].clone();
        self.call(
            reqwest::Method::POST,
            &format!("/api/plans/{plan}/commands"),
            Some(json!({"action": action, "commandId": format!("{action}-{}", uuid::Uuid::new_v4()), "expectedVersion": version})),
        )
        .await
    }

    async fn kill_switch(&self, engaged: bool) -> Value {
        self.post("/api/system/kill-switch", json!({ "engaged": engaged }))
            .await
    }

    async fn wait_for_plan(&self, plan: &str, state: &str, reason: &str) -> Value {
        let mut last = Value::Null;
        for _ in 0..300 {
            last = self.plan(plan).await;
            if last["state"] == state && last["reason"] == reason {
                return last;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("plan never reached {state}/{reason}: {last}")
    }
}

async fn wait_until<T, F, Fut>(what: &str, mut probe: F) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    for _ in 0..300 {
        if let Some(value) = probe().await {
            return value;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("timed out waiting for {what}");
}

fn mock_config(home: &Path, kind: Provider, base_url: String) -> (AppConfig, CredentialsConfig) {
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("create home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "mock".to_owned(),
        name: "mock".to_owned(),
        provider_kind: kind,
        auth_method: AuthMethod::ApiKey,
        default_model: MODEL.to_owned(),
        base_url: Some(base_url),
    }];
    config.default_profile_id = Some("mock".to_owned());
    config.security.hmac_auth_enabled = true;
    config.knowledge_graph.enabled = false;
    config.data_dir = home.to_path_buf();
    config.db_path = home.join("data.db");
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "mock".to_owned(),
        ProfileSecrets {
            api_key: Some("test-key".to_owned()),
            access_token: None,
            refresh_token: None,
            token_expires_at: None,
        },
    );
    (config, credentials)
}

async fn mock_provider(mock: Arc<Mock>) -> String {
    let base = serve(
        Router::new()
            .route("/v1/chat/completions", post(completions))
            .with_state(mock),
    )
    .await;
    format!("{base}/v1")
}

async fn open_db(home: &Path) -> sqlx::SqlitePool {
    rushdino_common::db::init_pool(&home.join("data.db"))
        .await
        .expect("open database")
}

fn write_artifact(name: &str, artifact: &Value) {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&path, serde_json::to_string_pretty(artifact).unwrap()).expect("write artifact");
}

async fn cron_runs(api: &Api, job: &str) -> Vec<Value> {
    api.get(&format!("/api/cron/{job}/runs")).await["items"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

#[tokio::test]
async fn engaging_pauses_plans_aborts_calls_blocks_cron_and_release_resumes_only_its_plans() {
    let home = tempfile::tempdir().expect("temp home");
    let mock = Arc::new(Mock::default());
    mock.hang.store(true, Ordering::SeqCst);
    let (config, credentials) = mock_config(
        home.path(),
        Provider::OpenAI,
        mock_provider(mock.clone()).await,
    );
    let app = support::build_test_app(home.path(), config, credentials).await;
    let api = Api::new(serve(app).await);
    let db = open_db(home.path()).await;

    let cron = api
        .post(
            "/api/cron",
            json!({
                "name": "Nightly ping",
                "schedule": {"kind": "every", "interval_seconds": 3600},
                "target": {"kind": "agent_turn", "message": "cron ping", "title": "Nightly ping"},
                "enabled": true
            }),
        )
        .await;
    let job = cron["id"].as_str().expect("cron id").to_owned();

    let killed_plan = api.start_new_plan("draft plan").await;
    wait_until("first node call to hang", || async {
        (mock.hung.load(Ordering::SeqCst) == 1).then_some(())
    })
    .await;
    let operator_plan = api.start_new_plan("draft second plan").await;
    wait_until("second node call to hang", || async {
        (mock.hung.load(Ordering::SeqCst) == 2).then_some(())
    })
    .await;
    let (status, paused_by_operator) = api.command(&operator_plan, "pause").await;
    assert_eq!(status, StatusCode::OK, "{paused_by_operator}");
    assert_eq!(paused_by_operator["reason"], "paused");

    let make_due = || async {
        sqlx::query("UPDATE cron_jobs SET next_run_at=? WHERE id=?")
            .bind((chrono::Utc::now() - chrono::Duration::minutes(1)).to_rfc3339())
            .bind(&job)
            .execute(&db)
            .await
            .expect("make cron job due");
    };
    make_due().await;
    let engaged = api.kill_switch(true).await;
    assert_eq!(engaged["engaged"], true, "{engaged}");
    assert_eq!(engaged["changedBy"], "operator:api", "{engaged}");
    assert_eq!(engaged["pausedPlans"], json!([killed_plan]), "{engaged}");

    wait_until("both in-flight provider calls to be dropped", || async {
        (mock.cancelled.load(Ordering::SeqCst) == 2).then_some(())
    })
    .await;
    api.wait_for_plan(&killed_plan, "waiting_for_input", "kill_switch")
        .await;
    let paused = wait_until("the killed attempt to be closed", || async {
        let detail = api.plan(&killed_plan).await;
        (detail["attempts"][0]["status"] == "failed").then_some(detail)
    })
    .await;
    assert_eq!(paused["reason"], "kill_switch", "{paused}");
    let attempts = paused["attempts"].as_array().expect("attempts");
    assert_eq!(attempts.len(), 1, "{paused}");
    assert_eq!(attempts[0]["error"], "kill_switch", "{paused}");
    assert!(
        paused["availableActions"]
            .as_array()
            .unwrap()
            .contains(&json!("resume")),
        "{paused}"
    );
    let still_operator_paused = api.plan(&operator_plan).await;
    assert_eq!(still_operator_paused["reason"], "paused");

    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(
        cron_runs(&api, &job).await.is_empty(),
        "scheduler fired while engaged"
    );

    api.post(&format!("/api/cron/{job}/run"), json!({})).await;
    let blocked = cron_runs(&api, &job).await;
    assert_eq!(blocked[0]["status"], "blocked", "{blocked:?}");
    assert!(
        blocked[0]["error"]
            .as_str()
            .is_some_and(|error| error.starts_with("kill_switch")),
        "{blocked:?}"
    );
    assert_eq!(mock.count("cron"), 0, "cron reached the provider");
    let cron_after_block = api.get(&format!("/api/cron/{job}")).await;
    assert_eq!(
        cron_after_block["job"]["consecutiveFailures"], 0,
        "{cron_after_block}"
    );

    let interactive = api.chat("hello while halted").await;
    assert_eq!(interactive["content"], "Still here.", "{interactive}");

    let (status, refused) = api.command(&operator_plan, "resume").await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["error"], "kill_switch_engaged", "{refused}");

    let state = api.get("/api/system/kill-switch").await;
    assert_eq!(state["engaged"], true, "{state}");

    mock.hang.store(false, Ordering::SeqCst);
    make_due().await;
    let released = api.kill_switch(false).await;
    assert_eq!(released["engaged"], false, "{released}");
    assert_eq!(released["resumedPlans"], json!([killed_plan]), "{released}");

    let completed = api
        .wait_for_plan(&killed_plan, "completed", "criteria_verified")
        .await;
    let operator_after = api.plan(&operator_plan).await;
    assert_eq!(
        operator_after["state"], "waiting_for_input",
        "{operator_after}"
    );
    assert_eq!(operator_after["reason"], "paused", "{operator_after}");
    let fired = wait_until("the due cron job to fire after release", || async {
        let runs = cron_runs(&api, &job).await;
        runs.iter()
            .any(|run| run["triggerKind"] == "schedule" && run["status"] == "ok")
            .then_some(runs)
    })
    .await;
    assert_eq!(mock.count("cron"), 1);

    write_artifact(
        "kill_switch.json",
        &json!({
            "engage": engaged,
            "pausedPlan": {"planId": killed_plan, "state": paused["state"], "reason": paused["reason"], "attempts": paused["attempts"]},
            "cancelledProviderCalls": mock.cancelled.load(Ordering::SeqCst),
            "blockedManualCronRun": blocked[0],
            "interactiveWhileEngaged": interactive["content"],
            "operatorResumeWhileEngaged": refused,
            "release": released,
            "resumedPlan": {"state": completed["state"], "reason": completed["reason"]},
            "operatorPausedPlan": {"planId": operator_plan, "state": operator_after["state"], "reason": operator_after["reason"]},
            "cronRunsAfterRelease": fired,
            "providerCalls": *mock.labels.lock().unwrap(),
        }),
    );
}

struct ServerProcess {
    child: tokio::process::Child,
    api: Api,
}

async fn start_server(home: &Path, port: u16) -> ServerProcess {
    let child = tokio::process::Command::new(env!("CARGO_BIN_EXE_rushdino-server"))
        .env("RUSHDINO_HOME", home)
        .env("RUST_LOG", "warn")
        .kill_on_drop(true)
        .spawn()
        .expect("spawn rushdino-server");
    let api = Api::new(format!("http://127.0.0.1:{port}"));
    wait_until("server to answer /healthz", || async {
        api.client
            .get(format!("{}/healthz", api.base))
            .send()
            .await
            .ok()
            .map(|_| ())
    })
    .await;
    ServerProcess { child, api }
}

impl ServerProcess {
    async fn kill(mut self) {
        self.child.kill().await.expect("kill server");
    }
}

#[tokio::test]
async fn kill_switch_stays_engaged_across_a_server_restart() {
    let home = tempfile::tempdir().expect("temp home");
    let mock = Arc::new(Mock::default());
    mock.hang.store(true, Ordering::SeqCst);
    let (mut config, credentials) = mock_config(
        home.path(),
        Provider::OpenAI,
        mock_provider(mock.clone()).await,
    );
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("free port");
        listener.local_addr().expect("addr").port()
    };
    config.host = "127.0.0.1".to_owned();
    config.port = port;
    config
        .save_to_path(&home.path().join("config.toml"))
        .expect("save config");
    credentials
        .save_to_path(&home.path().join("credentials.toml"))
        .expect("save credentials");
    std::fs::write(
        home.path().join("agents").join("software-engineer.md"),
        "---\nname: software-engineer\ndescription: Offline agent\n---\n\nYou are the offline test agent.\n",
    )
    .expect("seed agent");

    let first = start_server(home.path(), port).await;
    let plan = first.api.start_new_plan("draft plan").await;
    wait_until("node call to hang", || async {
        (mock.hung.load(Ordering::SeqCst) == 1).then_some(())
    })
    .await;
    first.kill().await;

    let db = open_db(home.path()).await;
    let engaged = KillSwitch::write(&db, true, "operator:cli")
        .await
        .expect("engage while down");
    db.close().await;

    let second = start_server(home.path(), port).await;
    let after_crash = second.api.get("/api/system/kill-switch").await;
    assert_eq!(after_crash["engaged"], true, "{after_crash}");
    assert_eq!(after_crash["changedBy"], "operator:cli", "{after_crash}");
    let recovered = second
        .api
        .wait_for_plan(&plan, "waiting_for_input", "kill_switch")
        .await;
    assert_eq!(recovered["attempts"][0]["status"], "failed", "{recovered}");
    assert_eq!(
        recovered["attempts"][0]["error"], "kill_switch",
        "{recovered}"
    );
    second.kill().await;

    let third = start_server(home.path(), port).await;
    let after_restart = third.api.get("/api/system/kill-switch").await;
    assert_eq!(after_restart["engaged"], true, "{after_restart}");
    assert_eq!(
        after_restart["changedAt"],
        json!(engaged.changed_at),
        "{after_restart}"
    );
    let still_paused = third
        .api
        .wait_for_plan(&plan, "waiting_for_input", "kill_switch")
        .await;
    third.kill().await;

    let db = open_db(home.path()).await;
    KillSwitch::write(&db, false, "operator:cli")
        .await
        .expect("release while down");
    db.close().await;
    mock.hang.store(false, Ordering::SeqCst);

    let fourth = start_server(home.path(), port).await;
    let released = fourth.api.get("/api/system/kill-switch").await;
    assert_eq!(released["engaged"], false, "{released}");
    let completed = fourth
        .api
        .wait_for_plan(&plan, "completed", "criteria_verified")
        .await;
    fourth.kill().await;

    write_artifact(
        "kill_switch_restart.json",
        &json!({
            "engagedWhileDown": engaged,
            "afterCrashRestart": after_crash,
            "planAfterCrashRestart": {"state": recovered["state"], "reason": recovered["reason"], "attempts": recovered["attempts"]},
            "afterSecondRestart": after_restart,
            "planAfterSecondRestart": {"state": still_paused["state"], "reason": still_paused["reason"]},
            "releasedWhileDown": released,
            "planAfterRelease": {"state": completed["state"], "reason": completed["reason"]},
        }),
    );
}

#[tokio::test]
async fn failing_cron_jobs_and_agents_are_auto_paused_and_resume_resets_them() {
    let home = tempfile::tempdir().expect("temp home");
    let mock = Arc::new(Mock::default());
    let provider = serve(
        Router::new()
            .route("/v1/messages", post(always_failing))
            .with_state(mock.clone()),
    )
    .await;
    let (config, credentials) = mock_config(home.path(), Provider::Anthropic, provider);
    assert_eq!(config.limits.consecutive_failures_before_pause, 3);
    let app = support::build_test_app(home.path(), config, credentials).await;
    let api = Api::new(serve(app).await);

    let job = api
        .post(
            "/api/cron",
            json!({
                "name": "Broken report",
                "schedule": {"kind": "every", "interval_seconds": 3600},
                "target": {"kind": "agent_turn", "message": "write the report", "title": "Broken report"},
                "enabled": true
            }),
        )
        .await["id"]
        .as_str()
        .expect("cron id")
        .to_owned();
    let fail_three_times = || async {
        let mut counts = Vec::new();
        for _ in 0..3 {
            let (status, body) = api
                .call(
                    reqwest::Method::POST,
                    &format!("/api/cron/{job}/run"),
                    Some(json!({})),
                )
                .await;
            assert!(!status.is_success(), "failing target succeeded: {body}");
            let detail = api.get(&format!("/api/cron/{job}")).await;
            counts.push(detail["job"]["consecutiveFailures"].clone());
        }
        counts
    };
    let counts = fail_three_times().await;
    assert_eq!(counts, vec![json!(1), json!(2), json!(3)]);
    let paused = api.get(&format!("/api/cron/{job}")).await;
    let paused_job = &paused["job"];
    assert_eq!(
        paused_job["pausedReason"], "auto_paused_failures",
        "{paused}"
    );
    assert_eq!(paused_job["state"], "paused", "{paused}");
    assert_eq!(paused_job["enabled"], false, "{paused}");
    let run_ids: Vec<Value> = paused["runs"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .map(|run| run["id"].clone())
        .collect();
    assert_eq!(paused_job["failingRunIds"], json!(run_ids), "{paused}");

    let resumed = api
        .post(&format!("/api/cron/{job}/resume"), json!({}))
        .await;
    assert_eq!(resumed["consecutiveFailures"], 0, "{resumed}");
    assert_eq!(resumed["pausedReason"], Value::Null, "{resumed}");
    assert_eq!(resumed["failingRunIds"], json!([]), "{resumed}");
    assert_eq!(resumed["state"], "active", "{resumed}");

    let repaused = fail_three_times().await;
    assert_eq!(repaused, vec![json!(1), json!(2), json!(3)]);
    let (status, reenabled) = api
        .call(
            reqwest::Method::PATCH,
            &format!("/api/cron/{job}"),
            Some(json!({"enabled": true})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{reenabled}");
    assert_eq!(reenabled["consecutiveFailures"], 0, "{reenabled}");
    assert_eq!(reenabled["pausedReason"], Value::Null, "{reenabled}");
    assert_eq!(reenabled["state"], "active", "{reenabled}");

    std::fs::write(
        home.path().join("agents").join("inbox-worker.md"),
        "---\nname: inbox-worker\ndescription: Processes assignments\ninbox_enabled: true\n---\n\nYou process assignments.\n",
    )
    .expect("seed inbox agent");
    let agent_health = || async {
        api.get("/api/agents").await["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|agent| agent["id"] == "inbox-worker")
            .cloned()
            .expect("inbox-worker listed")
    };
    for attempt in 1..=3 {
        api.post(
            "/api/agents/inbox-worker/assign",
            json!({"message": format!("assignment {attempt}")}),
        )
        .await;
        wait_until("agent failure to be counted", || async {
            let agent = agent_health().await;
            (agent["consecutiveFailures"] == attempt).then_some(())
        })
        .await;
    }
    let paused_agent = agent_health().await;
    assert_eq!(
        paused_agent["pausedReason"], "auto_paused_failures",
        "{paused_agent}"
    );
    assert_eq!(
        paused_agent["failingRunIds"].as_array().map(Vec::len),
        Some(3),
        "{paused_agent}"
    );
    let calls_when_paused = mock.count("failed");
    api.post(
        "/api/agents/inbox-worker/assign",
        json!({"message": "assignment while paused"}),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(
        mock.count("failed"),
        calls_when_paused,
        "a paused Agent reached the provider"
    );

    let resumed_agent = api.post("/api/agents/inbox-worker/resume", json!({})).await;
    assert_eq!(
        resumed_agent["pausedReason"],
        Value::Null,
        "{resumed_agent}"
    );
    assert_eq!(resumed_agent["consecutiveFailures"], 0, "{resumed_agent}");

    write_artifact(
        "auto_pause.json",
        &json!({
            "cronFailureCounts": counts,
            "pausedCronJob": paused_job,
            "resumedCronJob": resumed,
            "failureCountsAfterResume": repaused,
            "reenabledByUpdate": reenabled,
            "pausedAgent": paused_agent,
            "resumedAgent": resumed_agent,
            "providerCalls": mock.count("failed"),
        }),
    );
}
