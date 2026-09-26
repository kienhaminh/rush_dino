//! A Plan paused by the daily spend cap or the kill switch keeps its wall time.
//! Each test backdates the paused Plan's pause and deadline so that the original
//! deadline has passed with one hour of wall time left at pause, waits until the
//! deadline sweep fails a queued control Plan, and checks the paused Plan is
//! untouched. Resume must push the deadline to resume time plus that hour, and a
//! Plan still executing past its deadline must fail with `deadline_expired`.
//! Writes `$CARGO_TARGET_TMPDIR/pause_deadline_{budget,kill_switch}.json`.
//!
//! Failure modes this guards:
//! - the deadline sweep fails paused Plans;
//! - a node finishing while its Plan is paused fails the Plan on the old deadline;
//! - Resume keeps the original deadline, so the Plan fails right after it resumes;
//! - Resume restarts the full wall time instead of the time left at pause;
//! - an executing Plan past its deadline is no longer failed.
use crate::support;

use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use axum::{extract::State, routing::post, Json, Router};
use chrono::{DateTime, Utc};
use rushdino_common::{
    config::{AuthMethod, LimitsConfig, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use support::{
    signed::{serve, Signed},
    two_part_plan::{plan_graph, text_of, verification},
};

const MODEL: &str = "gpt-6-astra";
const SECRET: &str = "pause-deadline-operator-secret";
const LEFT_AT_PAUSE: i64 = 3_600;

#[derive(Default)]
struct Mock {
    hang_node_a: AtomicBool,
}

fn chunk(delta: Value, finish: &str) -> Value {
    json!({"id": "x", "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]})
}

async fn completions(State(mock): State<Arc<Mock>>, Json(body): Json<Value>) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let system = messages.first().map(text_of).unwrap_or_default();
    let last = messages.last().cloned().unwrap_or_default();
    let last_user = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .map(text_of)
        .unwrap_or_default();
    let text = |content: &str| (chunk(json!({"content": content}), "stop"), 1_000, 100);
    let (delta, prompt, completion) = if system.contains("isolated plan node") {
        if last_user.contains("Evaluate every success criterion") {
            text(&verification(&last_user))
        } else if last_user.contains("Write part A.") {
            if mock.hang_node_a.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_secs(600)).await;
            }
            (
                chunk(json!({"content": "Part A: the opening."}), "stop"),
                20_000,
                10_000,
            )
        } else {
            text("Part B: the closing.")
        }
    } else if last["role"] == "tool" {
        text("Plan drafted.")
    } else if last_user.contains("draft plan") {
        let call = json!({"tool_calls": [{"index": 0, "id": format!("call_{}", uuid::Uuid::new_v4().simple()), "type": "function",
            "function": {"name": "plan", "arguments": json!({"action": "create", "graph": plan_graph()}).to_string()}}]});
        (chunk(call, "tool_calls"), 1_000, 100)
    } else {
        text("Still here.")
    };
    let usage = json!({"id": "x", "object": "chat.completion.chunk", "choices": [],
        "usage": {"prompt_tokens": prompt, "completion_tokens": completion, "total_tokens": prompt + completion}});
    format!("data: {delta}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

struct Harness {
    api: Signed,
    db: sqlx::SqlitePool,
    mock: Arc<Mock>,
}

async fn start(home: &Path, limits: LimitsConfig) -> Harness {
    let mock = Arc::new(Mock::default());
    let base = serve(
        Router::new()
            .route("/v1/chat/completions", post(completions))
            .with_state(mock.clone()),
    )
    .await;
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("create home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    config.profiles = vec![ProviderProfile {
        id: "deadline-mock".to_owned(),
        name: "deadline-mock".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        default_model: MODEL.to_owned(),
        base_url: Some(format!("{base}/v1")),
    }];
    config.default_profile_id = Some("deadline-mock".to_owned());
    config.security.hmac_auth_enabled = true;
    config.limits = limits;
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.to_owned()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "deadline-mock".to_owned(),
        ProfileSecrets {
            api_key: Some("test-key".to_owned()),
            access_token: None,
            refresh_token: None,
            token_expires_at: None,
        },
    );
    let app = support::build_test_app(home, config, credentials).await;
    let api = Signed::new(serve(app).await, SECRET);
    let db = rushdino_common::db::init_pool(&home.join("data.db"))
        .await
        .expect("open db");
    Harness { api, db, mock }
}

impl Harness {
    async fn draft(&self, title: &str) -> String {
        let conversation = self
            .api
            .send(
                reqwest::Method::POST,
                "/api/conversations",
                json!({ "title": title }),
            )
            .await["id"]
            .as_str()
            .expect("conversation id")
            .to_owned();
        self.api.turn(&conversation, "draft plan").await;
        let plans = self.api.get("/api/plans").await;
        let items = plans["items"].as_array().expect("plans");
        let plan = items
            .iter()
            .find(|item| item["conversationId"] == conversation.as_str())
            .unwrap_or_else(|| panic!("no plan in {title}: {plans}"));
        plan["planId"].as_str().expect("plan id").to_owned()
    }

    async fn plan(&self, plan: &str) -> Value {
        self.api.get(&format!("/api/plans/{plan}")).await
    }

    async fn command(&self, plan: &str, action: &str) -> Value {
        let version = self.plan(plan).await["planVersion"].clone();
        self.api
            .send(
                reqwest::Method::POST,
                &format!("/api/plans/{plan}/commands"),
                json!({"action": action, "commandId": format!("{action}-{plan}-{version}"), "expectedVersion": version}),
            )
            .await
    }

    async fn wait(&self, plan: &str, what: &str, done: impl Fn(&Value) -> bool) -> Value {
        let mut last = Value::Null;
        for _ in 0..300 {
            last = self.plan(plan).await;
            if done(&last) {
                return last;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("plan never reached {what}: {last}")
    }

    async fn wait_state(&self, plan: &str, state: &str, reason: &str) -> Value {
        self.wait(plan, &format!("{state}/{reason}"), |p| {
            p["state"] == state && p["reason"] == reason
        })
        .await
    }

    async fn wait_running_attempt(&self, plan: &str) -> Value {
        self.wait(plan, "a running attempt", |p| {
            p["attempts"]
                .as_array()
                .is_some_and(|a| a.iter().any(|a| a["status"] == "running"))
        })
        .await
    }

    async fn set_times(&self, plan: &str, deadline: DateTime<Utc>, paused: Option<DateTime<Utc>>) {
        sqlx::query("UPDATE works SET deadline_at=?, paused_at=? WHERE work_id=?")
            .bind(stamp(deadline))
            .bind(paused.map(stamp))
            .bind(plan)
            .execute(&self.db)
            .await
            .expect("backdate plan");
    }

    /// Moves the paused Plan's original deadline into the past with an hour left
    /// at pause, then waits until the sweep fails the queued control Plan.
    async fn pass_deadline_while_paused(&self, paused: &str, control: &str) -> Value {
        let now = Utc::now();
        self.set_times(
            paused,
            now - chrono::Duration::seconds(LEFT_AT_PAUSE),
            Some(now - chrono::Duration::seconds(2 * LEFT_AT_PAUSE)),
        )
        .await;
        self.set_times(control, now - chrono::Duration::seconds(1), None)
            .await;
        let control = self.wait_state(control, "failed", "deadline_expired").await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        control
    }
}

fn stamp(value: DateTime<Utc>) -> String {
    value.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn date(value: &Value) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value.as_str().unwrap_or_else(|| panic!("date: {value}")))
        .expect("RFC 3339 date")
        .with_timezone(&Utc)
}

fn assert_left_after(plan: &Value, resumed_at: DateTime<Utc>, slack_ms: i64) {
    let left = (date(&plan["deadlineAt"]) - resumed_at).num_milliseconds();
    assert!(
        (left - LEFT_AT_PAUSE * 1_000).abs() <= slack_ms,
        "deadline is {left} ms after resume, expected {LEFT_AT_PAUSE} s: {plan}"
    );
    assert!(plan["pausedAt"].is_null(), "{plan}");
}

fn write_artifact(name: &str, artifact: &Value) {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&path, serde_json::to_string_pretty(artifact).unwrap()).expect("write artifact");
}

#[tokio::test]
async fn budget_paused_plan_keeps_its_wall_time_until_resume() {
    let home = tempfile::tempdir().expect("temp home");
    let h = start(
        home.path(),
        LimitsConfig {
            daily_usd_global: Some(0.5),
            ..Default::default()
        },
    )
    .await;

    let control = h.draft("control").await;
    let plan = h.draft("desktop").await;
    let created = h.plan(&plan).await;
    h.command(&plan, "start").await;
    let paused = h
        .wait_state(&plan, "waiting_for_input", "budget_exhausted")
        .await;
    assert!(paused["pausedAt"].is_string(), "{paused}");
    assert_eq!(paused["deadlineAt"], created["deadlineAt"], "{paused}");

    let control = h.pass_deadline_while_paused(&plan, &control).await;
    let still_paused = h.plan(&plan).await;
    assert_eq!(still_paused["state"], "waiting_for_input", "{still_paused}");
    assert_eq!(still_paused["reason"], "budget_exhausted", "{still_paused}");
    assert!(
        date(&still_paused["deadlineAt"]) < Utc::now(),
        "{still_paused}"
    );

    h.api
        .send(
            reqwest::Method::PATCH,
            "/api/config",
            json!({"limits": {"daily_usd_global": 100.0}}),
        )
        .await;
    let resume = h.command(&plan, "resume").await;
    assert_eq!(resume["state"], "executing", "{resume}");
    let resumed = h.plan(&plan).await;
    assert_left_after(&resumed, date(&resume["receipt"]["committedAt"]), 50);
    let completed = h.wait_state(&plan, "completed", "criteria_verified").await;
    assert_eq!(
        completed["deadlineAt"], resumed["deadlineAt"],
        "{completed}"
    );

    h.mock.hang_node_a.store(true, Ordering::SeqCst);
    let late = h.draft("late").await;
    h.command(&late, "start").await;
    h.wait_running_attempt(&late).await;
    h.set_times(&late, Utc::now() - chrono::Duration::seconds(1), None)
        .await;
    let expired = h.wait_state(&late, "failed", "deadline_expired").await;

    write_artifact(
        "pause_deadline_budget.json",
        &json!({
            "createdDeadlineAt": created["deadlineAt"],
            "paused": {"state": paused["state"], "reason": paused["reason"], "pausedAt": paused["pausedAt"], "deadlineAt": paused["deadlineAt"]},
            "control": {"state": control["state"], "reason": control["reason"]},
            "pastOriginalDeadline": {"state": still_paused["state"], "reason": still_paused["reason"], "pausedAt": still_paused["pausedAt"], "deadlineAt": still_paused["deadlineAt"]},
            "resumedAt": resume["receipt"]["committedAt"],
            "resumedDeadlineAt": resumed["deadlineAt"],
            "leftAtPauseSeconds": LEFT_AT_PAUSE,
            "completed": {"state": completed["state"], "reason": completed["reason"]},
            "executingPastDeadline": {"state": expired["state"], "reason": expired["reason"]},
        }),
    );
}

#[tokio::test]
async fn kill_switch_paused_plan_keeps_its_wall_time_until_release() {
    let home = tempfile::tempdir().expect("temp home");
    let h = start(home.path(), LimitsConfig::default()).await;

    let control = h.draft("control").await;
    let plan = h.draft("desktop").await;
    h.mock.hang_node_a.store(true, Ordering::SeqCst);
    h.command(&plan, "start").await;
    h.wait_running_attempt(&plan).await;
    h.api
        .send(
            reqwest::Method::POST,
            "/api/system/kill-switch",
            json!({"engaged": true}),
        )
        .await;
    let paused = h
        .wait_state(&plan, "waiting_for_input", "kill_switch")
        .await;
    assert!(paused["pausedAt"].is_string(), "{paused}");

    let control = h.pass_deadline_while_paused(&plan, &control).await;
    let still_paused = h.plan(&plan).await;
    assert_eq!(still_paused["state"], "waiting_for_input", "{still_paused}");
    assert_eq!(still_paused["reason"], "kill_switch", "{still_paused}");

    h.mock.hang_node_a.store(false, Ordering::SeqCst);
    let before_release = Utc::now();
    h.api
        .send(
            reqwest::Method::POST,
            "/api/system/kill-switch",
            json!({"engaged": false}),
        )
        .await;
    let after_release = Utc::now();
    let resumed = h
        .wait(&plan, "resumed", |p| p["state"] != "waiting_for_input")
        .await;
    let release_ms = (after_release - before_release).num_milliseconds();
    assert_left_after(
        &resumed,
        before_release + chrono::Duration::milliseconds(release_ms / 2),
        release_ms / 2 + 5,
    );
    let completed = h.wait_state(&plan, "completed", "criteria_verified").await;

    write_artifact(
        "pause_deadline_kill_switch.json",
        &json!({
            "paused": {"state": paused["state"], "reason": paused["reason"], "pausedAt": paused["pausedAt"], "deadlineAt": paused["deadlineAt"]},
            "control": {"state": control["state"], "reason": control["reason"]},
            "pastOriginalDeadline": {"state": still_paused["state"], "reason": still_paused["reason"], "deadlineAt": still_paused["deadlineAt"]},
            "releasedBetween": [stamp(before_release), stamp(after_release)],
            "resumedDeadlineAt": resumed["deadlineAt"],
            "leftAtPauseSeconds": LEFT_AT_PAUSE,
            "completed": {"state": completed["state"], "reason": completed["reason"]},
        }),
    );
}
