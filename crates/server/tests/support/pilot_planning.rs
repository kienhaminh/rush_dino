#![allow(dead_code)]
//! Public-seam helpers: qualify a fixture connection, resume, and wait for planning.
use crate::{fixture, probes};
use axum::http::StatusCode;
use rushdino_common::orchestration::{FakeProbeConfig, ProbeClass, ProbeTask};
use serde_json::Value;
use std::time::{Duration, Instant};

/// Fixture children spawned concurrently by parallel tests in one process can inherit
/// each other's pipe ends (macOS sets CLOEXEC after `pipe()`), delaying stdin EOF.
/// Production admits one unresolved invocation at a time; tests share one lock here.
pub async fn serial() -> tokio::sync::MutexGuard<'static, ()> {
    static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    SERIAL.lock().await
}

pub struct Planned {
    pub app: axum::Router,
    pub fake: FakeProbeConfig,
    pub work_id: String,
}

/// Admit a Work and observe all six planner probe classes on a fixture in `mode`.
pub async fn qualified_work(home: &std::path::Path, mode: &str) -> Planned {
    let executable = probes::write_probe_executable(home, &format!("fixture-{mode}"));
    let fake = probes::fake_probe_config(home, &executable, mode, 5_000);
    let mut config = fixture::config(home);
    probes::setup_fake_profile(&mut config, "fake", fake.clone());
    probes::set_budget_limits(&mut config, 30, 100, 300);
    let app =
        crate::support::build_test_app(home, config, fixture::credentials(fixture::SECRET)).await;
    let work = fixture::envelope();
    let (status, admitted) = fixture::request(
        app.clone(),
        "POST",
        "/api/orchestration/works",
        work.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{admitted}");
    let work_id = work["workId"].as_str().unwrap().to_owned();
    qualify(app.clone(), &work_id).await;
    Planned { app, fake, work_id }
}

pub async fn qualify(app: axum::Router, work_id: &str) {
    for class in probes::PROBE_CLASSES {
        let (_, _, observed) = probes::submit_work_probe(
            app.clone(),
            work_id,
            "fake",
            ProbeTask::Planner,
            class,
            (class == ProbeClass::Inference).then_some("fixture-model"),
        )
        .await;
        assert_eq!(observed["result"]["code"], "probe_supported", "{observed}");
    }
}

pub async fn snapshot(app: axum::Router, work_id: &str) -> Value {
    let (status, work) =
        fixture::request(app, "GET", &probes::work_path(work_id), Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{work}");
    work
}

pub fn resume_body(work: &Value) -> Value {
    probes::resume_command(
        work["workVersion"].as_u64().unwrap(),
        "fake",
        ProbeTask::Planner,
    )
}

pub async fn resume(app: axum::Router, work_id: &str, body: Value) -> (StatusCode, Value) {
    fixture::request(
        app,
        "POST",
        &format!("{}/commands", probes::work_path(work_id)),
        body,
    )
    .await
}

/// Poll public reads until no planning attempt is pending and dispatch has settled.
pub async fn wait_for_planning(app: axum::Router, work_id: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let work = snapshot(app.clone(), work_id).await;
        let attempts = work["planning"]["attempts"]
            .as_array()
            .unwrap_or_else(|| panic!("no planning view: {work}"));
        let pending = attempts.iter().any(|a| a["state"] == "pending");
        let undispatched = work["state"] == "queued" && work["revisionId"].is_null();
        if !attempts.is_empty() && !pending && work["state"] != "planning" && !undispatched {
            return work;
        }
        assert!(Instant::now() < deadline, "planning did not settle: {work}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

pub async fn events(app: axum::Router, work_id: &str) -> Vec<Value> {
    let (status, page) = fixture::request(
        app,
        "GET",
        &format!("{}/events?after=0&limit=200", probes::work_path(work_id)),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    page["items"].as_array().unwrap().clone()
}

pub fn event_types(events: &[Value]) -> Vec<String> {
    events
        .iter()
        .map(|e| e["type"].as_str().unwrap().to_owned())
        .collect()
}
