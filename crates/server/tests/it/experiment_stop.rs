//! Stopping an Experiment's Trials over the HTTP API, with one Trial
//! finished, one in flight on a model that never answers in time, and one
//! still queued:
//! - `POST /api/experiments/:id/stop` returns once every Trial has ended;
//! - the in-flight and queued Trials end `stopped` with `operator_stopped`,
//!   the finished one keeps its output and diff;
//! - the stopped Trial's copy and home are gone, its trace is closed, and
//!   its in-flight call is settled rather than left reserved;
//! - `/api/limits/today` reports the `experiment` cap next to the global one.
//!
//! Writes the Trials and the cap entry to `$CARGO_TARGET_TMPDIR/experiment_stop.json`.
//!
//! Failure modes this guards:
//! - stop aborts the task and leaves copies, Trial homes or running spans;
//! - stop deletes the finished Trial's diff artifact;
//! - a queued Trial starts after the stop;
//! - the app cannot show spend against the experiment cap.
use crate::{
    experiment_trials::{profile, secret, send},
    support::{
        self,
        server::{open_db, wait_until, write_artifact},
        signed::serve,
    },
    trial_workspace::git,
};

use std::time::{Duration, Instant};

use axum::{
    http::{Method, StatusCode},
    routing::post,
    Json, Router,
};
use rushdino_common::{AppConfig, CredentialsConfig};
use serde_json::{json, Value};

const FAST: &str = "gpt-6-quick";
const SLOW: &str = "gpt-6-glacial";

async fn completions(Json(body): Json<Value>) -> String {
    if body["model"] == SLOW {
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
    let chunk = json!({
        "id": "x", "object": "chat.completion.chunk",
        "choices": [{"index": 0, "delta": {"content": "done"}, "finish_reason": "stop"}],
    });
    let usage = json!({
        "id": "x", "object": "chat.completion.chunk", "choices": [],
        "usage": {"prompt_tokens": 100, "completion_tokens": 10, "total_tokens": 110},
    });
    format!("data: {chunk}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

async fn trials(app: &Router, experiment: &str, input: &str) -> Vec<Value> {
    let (status, view) = send(
        app,
        Method::GET,
        &format!("/api/experiments/{experiment}/inputs/{input}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    view["trials"].as_array().unwrap().clone()
}

fn of<'a>(trials: &'a [Value], variant: &str) -> &'a Value {
    trials
        .iter()
        .find(|t| t["variantId"] == variant)
        .expect("trial of variant")
}

#[tokio::test]
async fn stop_ends_running_and_queued_trials() {
    let home = tempfile::tempdir().expect("temp home");
    let project_dir = tempfile::tempdir().expect("project dir");
    let project = project_dir.path();
    std::fs::write(project.join("README.md"), "base\n").unwrap();
    git(project, &["init", "-q"]);
    git(project, &["add", "-A"]);
    git(project, &["commit", "-qm", "base"]);

    let base = serve(Router::new().route("/v1/chat/completions", post(completions))).await;
    rushdino_common::init::ensure_rushdino_dir_at(home.path()).expect("init home");
    let mut config =
        AppConfig::load_from_path(&home.path().join("config.toml")).expect("default config");
    config.profiles = vec![profile("fast", FAST, &base), profile("slow", SLOW, &base)];
    config.background_model = Some(rushdino_common::config::BackgroundModel::new(
        "fast".to_owned(),
        FAST.to_owned(),
    ));
    config.knowledge_graph.enabled = false;
    config.experiments.max_parallel = 1;
    let mut credentials = CredentialsConfig::default();
    for id in ["fast", "slow"] {
        credentials.profiles.insert(id.to_owned(), secret());
    }
    let app = support::build_test_app(home.path(), config, credentials).await;
    let pool = open_db(home.path()).await;

    let (_, created) = send(
        &app,
        Method::POST,
        "/api/projects",
        json!({"name": "Stop fixture", "path": project.display().to_string()}),
    )
    .await;
    let project_id = created["id"].as_str().unwrap().to_owned();
    let (_, experiment) = send(
        &app,
        Method::POST,
        "/api/experiments",
        json!({"name": "Stop"}),
    )
    .await;
    let exp = experiment["id"].as_str().unwrap().to_owned();
    let mut variants = Vec::new();
    for (name, spec) in [
        ("Fast", json!({"profileId": "fast"})),
        ("Slow", json!({"profileId": "slow"})),
        (
            "Slow, tight",
            json!({"profileId": "slow", "compaction": {"threshold": 0.6}}),
        ),
    ] {
        let (status, saved) = send(
            &app,
            Method::POST,
            &format!("/api/experiments/{exp}/variants"),
            json!({"name": name, "spec": spec}),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{saved}");
        variants.push(saved["variant"]["id"].as_str().unwrap().to_owned());
    }
    let (fast, slow, queued) = (&variants[0], &variants[1], &variants[2]);

    let (status, run) = send(
        &app,
        Method::POST,
        &format!("/api/experiments/{exp}/trials"),
        json!({"input": "summarise", "repeats": 1, "projectId": project_id}),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{run}");
    let input = run["input"]["id"].as_str().unwrap().to_owned();
    let running = wait_until("the slow Trial to start", || async {
        let all = trials(&app, &exp, &input).await;
        (of(&all, fast)["status"] == "completed" && of(&all, slow)["status"] == "running")
            .then_some(all)
    })
    .await;
    let slow_id = of(&running, slow)["id"].as_str().unwrap().to_owned();
    let slow_dir = home.path().join("trials").join(&slow_id);
    assert!(slow_dir.join("workspace").exists(), "copy while running");

    let started = Instant::now();
    let (status, body) = send(
        &app,
        Method::POST,
        &format!("/api/experiments/{exp}/stop"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "stop waited for the model"
    );

    let after = trials(&app, &exp, &input).await;
    for variant in [slow, queued] {
        let trial = of(&after, variant);
        assert_eq!(trial["status"], "stopped", "{trial}");
        assert_eq!(trial["error"], "operator_stopped", "{trial}");
    }
    assert!(
        of(&after, queued)["startedAt"].is_null(),
        "queued Trial started"
    );
    let finished = of(&after, fast);
    assert_eq!(finished["status"], "completed", "{finished}");
    assert_eq!(finished["output"], "done", "{finished}");
    assert!(!slow_dir.join("workspace").exists(), "copy left behind");
    assert!(!slow_dir.join("home").exists(), "Trial home left behind");
    let (status, diff) = send(
        &app,
        Method::GET,
        &format!(
            "/api/experiments/{exp}/trials/{}/diff",
            finished["id"].as_str().unwrap()
        ),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "finished diff kept: {diff}");

    let trace_id = of(&after, slow)["traceId"].as_str().unwrap().to_owned();
    let root_status = wait_until("the stopped Trial's trace to close", || async {
        let status: Option<String> = sqlx::query_scalar(
            "SELECT status FROM trace_spans WHERE trace_id = ? AND parent_span_id IS NULL",
        )
        .bind(&trace_id)
        .fetch_optional(&pool)
        .await
        .expect("root span");
        status.filter(|status| status != "running")
    })
    .await;

    wait_until("the stopped call's reservation to settle", || async {
        let reserved: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM spend_ledger WHERE status = 'reserved'")
                .fetch_one(&pool)
                .await
                .expect("reserved count");
        (reserved == 0).then_some(())
    })
    .await;
    let (status, limits) = send(&app, Method::GET, "/api/limits/today", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{limits}");
    assert_eq!(limits["caps"][0]["scope"], "global", "{limits}");
    let cap = limits["caps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["scope"] == "experiment")
        .cloned()
        .expect("experiment cap");
    assert_eq!(cap["capUsd"], 5.0, "{cap}");

    write_artifact(
        "experiment_stop.json",
        &json!({"trials": after, "rootStatus": root_status, "experimentCap": cap}),
    );
}
