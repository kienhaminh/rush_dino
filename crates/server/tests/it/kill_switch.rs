//! Kill switch and auto-pause, end to end over HMAC-signed HTTP against a mock
//! provider and schema 4 script Workflows. Four looping blocker scripts hold
//! every dispatcher slot, so the Workflows started after them are executing
//! with no attempt in flight. Engaging the switch pauses all executing Workflows
//! with `kill_switch`, stops the in-flight scripts, keeps cron from firing and
//! leaves interactive turns answering. A killed script attempt may have had
//! effects, so its Workflow becomes `unknown` and is not resumed; releasing
//! resumes only the Workflows the switch paused with nothing in flight and lets
//! the due cron job fire. Engaging in the database while the server is down
//! after a crash pauses the idle Workflow at start, the switch survives a real
//! restart, and a release written while down resumes the Workflow at start.
//! A cron job and an Agent whose provider always fails are paused after the
//! configured number of failures, and resuming resets them.
//! Each test writes a JSON artifact to `$CARGO_TARGET_TMPDIR`.
//!
//! Failure modes this guards:
//! - an in-flight script keeps running after the switch engages;
//! - a killed script attempt is reported as finished or silently retried;
//! - a Workflow paused with nothing in flight fails, or counts an attempt;
//! - release resumes a Workflow the operator paused, or one left `unknown`;
//! - an operator Resume succeeds while the switch is engaged;
//! - the scheduler fires or a manual cron run reaches the provider while engaged;
//! - interactive turns are refused while engaged;
//! - the switch is kept only in memory and resets on restart;
//! - a state change made while the server was down is not applied to Workflows;
//! - crash recovery turns an idle `kill_switch` pause into `unknown`;
//! - re-enabling a cron job by update keeps its auto-pause;
//! - kill-switch blocks count as cron failures;
//! - auto-pause never triggers, triggers early, or resume keeps the counter.
use crate::support;

use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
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
use serde_json::{json, Value};
use support::{
    server::{open_db, start_server, wait_until, write_artifact},
    signed::{serve, Signed},
    text_of,
    two_part_workflow::{
        enable_scripts, script_graph, script_node, slot_blocker_graph, DISPATCH_SLOTS as SLOTS,
    },
};

const SECRET: &str = "kill-switch-operator-secret";

#[derive(Default)]
struct Mock {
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

fn note_graph(objective: &str) -> Value {
    script_graph(
        objective,
        &["Part A is written"],
        vec![script_node("a", &[], "Part A: the opening.", 60)],
    )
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

async fn completions(State(mock): State<Arc<Mock>>, Json(body): Json<Value>) -> Response {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let last_user = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .map(text_of)
        .unwrap_or_default();
    let (label, response) = if last_user.contains("cron ping") {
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
        [("retry-after", "0")],
        Json(json!({"type": "error", "error": {"type": "api_error", "message": "mock outage"}})),
    )
        .into_response()
}

type Api = Signed;

impl Signed {
    async fn chat(&self, message: &str) -> Value {
        self.post(
            "/api/chat",
            json!({"message": message, "conversation_id": "desktop"}),
        )
        .await
    }

    async fn workflow(&self, id: &str) -> Value {
        self.get(&format!("/api/workflows/{id}")).await
    }

    async fn project(&self, home: &Path) -> String {
        let workspace = home.join("project-workspace");
        std::fs::create_dir_all(&workspace).expect("project workspace");
        let project = self
            .post(
                "/api/projects",
                json!({"name": "Kill switch", "path": workspace}),
            )
            .await;
        project["id"].as_str().expect("project id").to_owned()
    }

    /// Starts an approved fixed Workflow through its Task.
    async fn start_new_workflow(&self, project: &str, graph: Value) -> String {
        let key = uuid::Uuid::new_v4().simple().to_string();
        let criteria = graph["criteria"].clone();
        let process = self.post("/api/processes", json!({
            "expectedVersion": 0, "name": format!("Kill switch {key}"),
            "purpose": "Exercise kill switch lifecycle", "instructions": "Run the approved graph",
            "completionCriteria": criteria, "enabled": true, "maxNodes": 4,
            "mode": "fixed", "validator": graph["validator"], "graph": graph
        })).await;
        let process_id = process["id"]
            .as_str()
            .unwrap_or_else(|| panic!("process: {process}"));
        let approved = self
            .post(
                &format!("/api/processes/{process_id}/approve"),
                json!({"expectedVersion": 1}),
            )
            .await;
        assert_eq!(approved["reviewState"], "approved", "{approved}");
        let task = self
            .post(
                "/api/tasks",
                json!({
                    "commandId": format!("create-{key}"), "expectedVersion": 0,
                    "title": "Exercise kill switch lifecycle", "request": "Run the approved graph",
                    "criteria": criteria, "projectId": project, "workflowSelection": "pinned",
                    "preferredProcessId": process_id
                }),
            )
            .await;
        let task_id = task["id"]
            .as_str()
            .unwrap_or_else(|| panic!("task: {task}"));
        let started = self
            .post(
                &format!("/api/tasks/{task_id}/commands"),
                json!({
                    "action": "start", "commandId": format!("start-{key}"), "expectedVersion": 0
                }),
            )
            .await;
        assert!(started.get("error").is_none(), "start: {started}");
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let task = self.get(&format!("/api/tasks/{task_id}")).await;
                if let Some(id) = task["phases"][0]["workflowId"].as_str() {
                    let (status, workflow) = self
                        .call(reqwest::Method::GET, &format!("/api/workflows/{id}"), None)
                        .await;
                    if status.is_success() && workflow["state"] != "queued" {
                        return id.to_owned();
                    }
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("Task Workflow to start")
    }

    /// Starts the blockers and waits until they hold every dispatcher slot.
    async fn fill_slots(&self, project: &str) -> String {
        let blocker = self.start_new_workflow(project, slot_blocker_graph()).await;
        wait_until("the blockers to hold every slot", || async {
            let detail = self.workflow(&blocker).await;
            let running = detail["attempts"].as_array().map_or(0, |attempts| {
                attempts
                    .iter()
                    .filter(|attempt| attempt["status"] == "running")
                    .count()
            });
            (running == SLOTS).then_some(())
        })
        .await;
        blocker
    }

    async fn command(&self, workflow: &str, action: &str) -> (StatusCode, Value) {
        let version = self.workflow(workflow).await["workflowVersion"].clone();
        self.call(
            reqwest::Method::POST,
            &format!("/api/workflows/{workflow}/commands"),
            Some(json!({"action": action, "commandId": format!("{action}-{}", uuid::Uuid::new_v4()), "expectedVersion": version})),
        )
        .await
    }

    async fn kill_switch(&self, engaged: bool) -> Value {
        self.post("/api/system/kill-switch", json!({ "engaged": engaged }))
            .await
    }

    async fn wait_for_workflow_reason(&self, workflow: &str, state: &str, reason: &str) -> Value {
        let mut last = Value::Null;
        for _ in 0..300 {
            last = self.workflow(workflow).await;
            if last["state"] == state && last["reason"] == reason {
                return last;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("workflow never reached {state}/{reason}: {last}")
    }
}

/// The blocker's attempts after a kill: each closed as `unknown`, so its
/// Workflow waits for reconciliation instead of a retry.
fn assert_killed_blocker(blocker: &Value, reason: &str) {
    assert_eq!(blocker["state"], "unknown", "{blocker}");
    assert_eq!(blocker["reason"], reason, "{blocker}");
    let attempts = blocker["attempts"].as_array().expect("blocker attempts");
    assert_eq!(attempts.len(), SLOTS, "{blocker}");
    assert!(
        attempts
            .iter()
            .all(|attempt| attempt["status"] == "unknown"),
        "{blocker}"
    );
    assert!(
        blocker["availableActions"]
            .as_array()
            .is_some_and(|actions| actions.contains(&json!("reconcile"))),
        "{blocker}"
    );
}

fn mock_config(home: &Path, kind: Provider, base_url: String) -> (AppConfig, CredentialsConfig) {
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("create home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    // Keep each profile's model in the provider family selected by its profile.
    let model = if matches!(kind, Provider::OpenAI) {
        "gpt-6.1-terra"
    } else {
        "claude-3-7-sonnet"
    };
    config.profiles = vec![ProviderProfile {
        id: "mock".to_owned(),
        name: "mock".to_owned(),
        provider_kind: kind,
        auth_method: AuthMethod::ApiKey,
        base_url: Some(base_url),
    }];
    config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
        profile_id: "mock".to_owned(),
        model: model.to_owned(),
    });
    config.knowledge_graph.enabled = false;
    config.data_dir = home.to_path_buf();
    config.db_path = home.join("data.db");
    enable_scripts(&mut config);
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
            .merge(crate::support::responses_mock::routes(post(completions)))
            .with_state(mock),
    )
    .await;
    format!("{base}/v1")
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
    let (config, credentials) = mock_config(
        home.path(),
        Provider::OpenAI,
        mock_provider(mock.clone()).await,
    );
    let app = support::build_test_app(home.path(), config, credentials).await;
    let api = Api::new(serve(app).await, SECRET);
    let db = open_db(home.path()).await;
    let project = api.project(home.path()).await;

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

    let blocker = api.fill_slots(&project).await;
    let killed_plan = api
        .start_new_workflow(&project, note_graph("Write a note"))
        .await;
    let operator_plan = api
        .start_new_workflow(&project, note_graph("Write a second note"))
        .await;
    let (status, paused_by_operator) = api.command(&operator_plan, "pause").await;
    assert_eq!(status, StatusCode::OK, "{paused_by_operator}");
    assert_eq!(paused_by_operator["reason"], "paused");
    let queued = api.workflow(&killed_plan).await;
    assert_eq!(queued["state"], "executing", "{queued}");
    assert_eq!(queued["attempts"], json!([]), "{queued}");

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
    // The blocker's killed scripts may settle it as `unknown` before the pause
    // sweep, so it is listed only when the sweep wins that race.
    let paused_ids = engaged["pausedWorkflows"]
        .as_array()
        .expect("paused Workflows");
    assert!(paused_ids.contains(&json!(killed_plan)), "{engaged}");
    assert!(
        paused_ids
            .iter()
            .all(|id| *id == json!(killed_plan) || *id == json!(blocker)),
        "{engaged}"
    );

    let killed = wait_until("every killed attempt to settle", || async {
        let detail = api.workflow(&blocker).await;
        (detail["state"] == "unknown"
            && detail["attempts"]
                .as_array()
                .is_some_and(|attempts| attempts.iter().all(|a| a["status"] != "running")))
        .then_some(detail)
    })
    .await;
    assert_killed_blocker(&killed, "node_outcome_unknown");
    for attempt in killed["attempts"].as_array().unwrap() {
        assert!(
            attempt["error"]
                .as_str()
                .is_some_and(|error| error.starts_with("kill_switch")),
            "{killed}"
        );
    }
    let stopped = wait_until("the looping scripts to be stopped", || async {
        let live: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM command_executions WHERE state IN ('queued', 'running')",
        )
        .fetch_one(&db)
        .await
        .expect("live executions");
        (live == 0).then_some(live)
    })
    .await;
    // Keep the switch engaged across dispatcher ticks before checking resumability.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let paused = api
        .wait_for_workflow_reason(&killed_plan, "waiting_for_input", "kill_switch")
        .await;
    assert_eq!(paused["attempts"], json!([]), "{paused}");
    assert!(
        paused["availableActions"]
            .as_array()
            .unwrap()
            .contains(&json!("resume")),
        "{paused}"
    );
    let still_operator_paused = api.workflow(&operator_plan).await;
    assert_eq!(still_operator_paused["reason"], "paused");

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

    make_due().await;
    let released = api.kill_switch(false).await;
    assert_eq!(released["engaged"], false, "{released}");
    assert_eq!(
        released["resumedWorkflows"],
        json!([killed_plan]),
        "{released}"
    );

    let completed = api
        .wait_for_workflow_reason(&killed_plan, "completed", "criteria_verified")
        .await;
    let blocker_after = api.workflow(&blocker).await;
    assert_killed_blocker(&blocker_after, "node_outcome_unknown");
    let operator_after = api.workflow(&operator_plan).await;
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
            "killedBlocker": {"workflowId": blocker, "state": killed["state"], "reason": killed["reason"], "attempts": killed["attempts"]},
            "liveExecutionsAfterEngage": stopped,
            "pausedWorkflow": {"workflowId": killed_plan, "state": paused["state"], "reason": paused["reason"], "attempts": paused["attempts"]},
            "blockedManualCronRun": blocked[0],
            "interactiveWhileEngaged": interactive["content"],
            "operatorResumeWhileEngaged": refused,
            "release": released,
            "resumedWorkflow": {"state": completed["state"], "reason": completed["reason"]},
            "operatorPausedPlan": {"workflowId": operator_plan, "state": operator_after["state"], "reason": operator_after["reason"]},
            "cronRunsAfterRelease": fired,
            "providerCalls": *mock.labels.lock().unwrap(),
        }),
    );
}

#[tokio::test]
async fn kill_switch_stays_engaged_across_a_server_restart() {
    let home = tempfile::tempdir().expect("temp home");
    let mock = Arc::new(Mock::default());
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

    let first = start_server(home.path(), port, SECRET).await;
    let project = first.api.project(home.path()).await;
    let blocker = first.api.fill_slots(&project).await;
    let workflow = first
        .api
        .start_new_workflow(&project, note_graph("Write a note"))
        .await;
    let queued = first.api.workflow(&workflow).await;
    assert_eq!(queued["state"], "executing", "{queued}");
    assert_eq!(queued["attempts"], json!([]), "{queued}");
    first.kill().await;

    let db = open_db(home.path()).await;
    let engaged = KillSwitch::write(&db, true, "operator:cli")
        .await
        .expect("engage while down");
    db.close().await;

    let second = start_server(home.path(), port, SECRET).await;
    let after_crash = second.api.get("/api/system/kill-switch").await;
    assert_eq!(after_crash["engaged"], true, "{after_crash}");
    assert_eq!(after_crash["changedBy"], "operator:cli", "{after_crash}");
    let recovered = second
        .api
        .wait_for_workflow_reason(&workflow, "waiting_for_input", "kill_switch")
        .await;
    assert_eq!(recovered["attempts"], json!([]), "{recovered}");
    let interrupted = second
        .api
        .wait_for_workflow_reason(&blocker, "unknown", "interrupted_node")
        .await;
    assert_killed_blocker(&interrupted, "interrupted_node");
    second.kill().await;

    let third = start_server(home.path(), port, SECRET).await;
    let after_restart = third.api.get("/api/system/kill-switch").await;
    assert_eq!(after_restart["engaged"], true, "{after_restart}");
    assert_eq!(
        after_restart["changedAt"],
        json!(engaged.changed_at),
        "{after_restart}"
    );
    let still_paused = third
        .api
        .wait_for_workflow_reason(&workflow, "waiting_for_input", "kill_switch")
        .await;
    third.kill().await;

    let db = open_db(home.path()).await;
    KillSwitch::write(&db, false, "operator:cli")
        .await
        .expect("release while down");
    db.close().await;

    let fourth = start_server(home.path(), port, SECRET).await;
    let released = fourth.api.get("/api/system/kill-switch").await;
    assert_eq!(released["engaged"], false, "{released}");
    let completed = fourth
        .api
        .wait_for_workflow_reason(&workflow, "completed", "criteria_verified")
        .await;
    let blocker_after = fourth.api.workflow(&blocker).await;
    assert_killed_blocker(&blocker_after, "interrupted_node");
    fourth.kill().await;

    write_artifact(
        "kill_switch_restart.json",
        &json!({
            "engagedWhileDown": engaged,
            "afterCrashRestart": after_crash,
            "planAfterCrashRestart": {"state": recovered["state"], "reason": recovered["reason"], "attempts": recovered["attempts"]},
            "interruptedBlocker": {"state": interrupted["state"], "reason": interrupted["reason"], "attempts": interrupted["attempts"]},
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
            .route("/v1/responses", post(always_failing))
            .with_state(mock.clone()),
    )
    .await;
    let (mut config, credentials) =
        mock_config(home.path(), Provider::OpenAI, format!("{provider}/v1"));
    assert_eq!(config.limits.consecutive_failures_before_pause, 6);
    // Default is 6; keep this IT's failure loops at 3 so pause mechanics stay covered cheaply.
    config.limits.consecutive_failures_before_pause = 3;
    let app = support::build_test_app(home.path(), config, credentials).await;
    let api = Api::new(serve(app).await, SECRET);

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

    assert_eq!(
        mock.count("failed"),
        27,
        "nine failures retain three attempts each"
    );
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
