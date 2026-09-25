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
    qualified_work_with(home, mode, |_| {}).await
}

/// As [`qualified_work`], with a final adjustment to the server config.
pub async fn qualified_work_with(
    home: &std::path::Path,
    mode: &str,
    adjust: impl FnOnce(&mut rushdino_common::AppConfig),
) -> Planned {
    let executable = probes::write_probe_executable(home, &format!("fixture-{mode}"));
    let fake = probes::fake_probe_config(home, &executable, mode, 5_000);
    let mut config = fixture::config(home);
    probes::setup_fake_profile(&mut config, "fake", fake.clone());
    probes::set_budget_limits(&mut config, 30, 100, 300);
    adjust(&mut config);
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

pub fn cancel_body() -> Value {
    serde_json::json!({
        "schemaVersion": 1,
        "commandId": uuid::Uuid::new_v4().to_string(),
        "operation": "cancel",
    })
}

/// Poll the public snapshot until `done` holds (bounded).
pub async fn wait_for_work(
    app: axum::Router,
    work_id: &str,
    done: impl Fn(&Value) -> bool,
) -> Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let work = snapshot(app.clone(), work_id).await;
        if done(&work) {
            return work;
        }
        assert!(Instant::now() < deadline, "Work did not settle: {work}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Wait for a file the fixture or a server barrier writes.
pub async fn wait_for_file(path: &std::path::Path) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !path.exists() {
        assert!(
            Instant::now() < deadline,
            "{} never appeared",
            path.display()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// PID the fixture recorded under its HOME.
pub async fn fixture_pid(fake: &FakeProbeConfig, name: &str) -> i32 {
    let path = fake.home.join(name);
    wait_for_file(&path).await;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(pid) = std::fs::read_to_string(&path)
            .unwrap_or_default()
            .trim()
            .parse()
        {
            return pid;
        }
        assert!(Instant::now() < deadline, "{} has no pid", path.display());
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Liveness of a real process, not an API snapshot. Zombies awaiting reap count as gone.
pub fn alive(pid: i32) -> bool {
    if unsafe { libc::kill(pid, 0) } != 0 {
        return false;
    }
    let state = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .unwrap_or_default();
    !state.is_empty() && !state.starts_with('Z')
}

/// Poll until the process is gone (bounded), for kills delivered asynchronously.
pub async fn wait_gone(pid: i32) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while alive(pid) {
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    true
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
