#![allow(dead_code)]

use crate::fixture;
use axum::http::StatusCode;
use rushdino_common::{
    orchestration::{FakeProbeConfig, ProbeClass, ProbeTask},
    AppConfig, PilotConnectionProfile, PilotScope,
};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

pub const PROBE_CLASSES: [ProbeClass; 6] = [
    ProbeClass::Metadata,
    ProbeClass::Protocol,
    ProbeClass::Auth,
    ProbeClass::Inference,
    ProbeClass::Tool,
    ProbeClass::Lifecycle,
];

pub const PARENT_SENTINEL: &str = "RUSHDINO_PROBE_PARENT_SECRET_SENTINEL";
pub const STDOUT_SENTINEL: &str = "PROBE_STDOUT_SECRET_SENTINEL";
pub const STDERR_SENTINEL: &str = "PROBE_STDERR_SECRET_SENTINEL";

/// Fixture protocol executable. The adapter invokes this as
/// `--rushdino-probe-v1 <class>` and sends `{task, requestedModel}` on stdin.
pub const FAKE_PROBE_SCRIPT: &str = r##"#!/usr/bin/env python3
import json
import os
import sys
import time
from pathlib import Path

home = Path(os.environ["HOME"])
args = sys.argv[1:]
with (home / "launches").open("a", encoding="utf-8") as launches:
    launches.write(" ".join(args) + "\n")

try:
    request = json.load(sys.stdin)
except Exception:
    request = {}

mode = os.environ.get("RUSHDINO_FIXTURE_ACCOUNT_ID", "")
clean_env = (
    os.environ.get("XDG_CONFIG_HOME")
    and os.environ.get("XDG_CONFIG_HOME") != os.environ.get("HOME")
    and os.environ.get("PATH") == "/usr/bin"
    and "RUSHDINO_HOME" not in os.environ
    and "RUSHDINO_PROBE_PARENT_SENTINEL" not in os.environ
)

if args == ["--rushdino-plan-v1"]:
    # Fixture planner protocol: a synthetic serial plan built only from the input.
    if not clean_env or request.get("protocolVersion") != 1:
        sys.exit(3)
    first_repairable = mode in ("plan-repair", "plan-repair-hold") and request.get("repair") is None
    if mode in ("plan-tree", "plan-escape"):
        # A worker with one descendant; plan-escape's descendant leaves the process group.
        (home / "worker.pid").write_text(str(os.getpid()), encoding="utf-8")
        child = os.fork()
        if child == 0:
            if mode == "plan-escape":
                os.setsid()
            quiet = os.open(os.devnull, os.O_RDWR)
            for fd in (0, 1, 2):
                os.dup2(quiet, fd)
            (home / "descendant.pid").write_text(str(os.getpid()), encoding="utf-8")
            time.sleep(8)
            os._exit(0)
        while not (home / "descendant.pid").exists():
            time.sleep(0.01)
        (home / "plan-started").write_text("started", encoding="utf-8")
        deadline = time.monotonic() + 8
        while not (home / "plan-release").exists() and time.monotonic() < deadline:
            time.sleep(0.01)
    if mode == "plan-hold" or (mode == "plan-repair-hold" and first_repairable):
        (home / "plan-started").write_text("started", encoding="utf-8")
        deadline = time.monotonic() + 4
        while not (home / "plan-release").exists() and time.monotonic() < deadline:
            time.sleep(0.01)
    if mode == "plan-malformed":
        sys.stdout.write("PLAN_STDOUT_SECRET_SENTINEL not json")
        sys.stderr.write("PLAN_STDERR_SECRET_SENTINEL")
        sys.exit(0)
    tests = request.get("approvedTests") or ["missing"]
    editable = (request.get("editablePaths") or ["src"])[0]
    nodes = [
        {"id": "code-1", "role": "code", "instructions": "Apply the requested change",
         "requirements": {"model": "fixture-model", "effort": "medium"},
         "inputs": [f"workspace:{editable}"], "outputs": [f"workspace:{editable}/fix.rs"],
         "timeoutSeconds": 30, "maxAttempts": 2},
        {"id": "test-1", "role": "test", "dependsOn": ["code-1"], "instructions": "Run approved tests",
         "requirements": {"effort": "low"}, "inputs": ["node:code-1"],
         "outputs": ["artifact:test-report"], "timeoutSeconds": 30, "maxAttempts": 1,
         "testRefs": [tests[0]]},
        {"id": "review-1", "role": "review", "dependsOn": ["test-1"], "instructions": "Review the candidate",
         "requirements": {"effort": "high"}, "inputs": ["node:code-1", "node:test-1"],
         "timeoutSeconds": 30, "maxAttempts": 1},
    ]
    if mode == "plan-invalid" or first_repairable:
        nodes = nodes[:2] if first_repairable else nodes
        if mode == "plan-invalid":
            nodes[0]["dependsOn"] = ["review-1"]
    if mode == "plan-forbidden":
        nodes[1]["argv"] = ["sh", "-c", "PLAN_FORBIDDEN_SECRET_SENTINEL"]
    plan = {
        "schemaVersion": 1,
        "objectiveRef": request.get("objectiveRef"),
        "criteriaRefs": [c["ref"] for c in request.get("criteria", [])],
        "nodes": nodes,
        "limits": {"maxReplans": 0, "maxRepairAttempts": 1},
        "completionPolicy": {"requiredStages": ["code", "test", "review"], "requireAllCriteria": True},
    }
    limit = request.get("limits", {}).get("tokenLimit", 1)
    reply = {
        "protocolVersion": 1,
        "actualTokens": limit + 1 if mode == "plan-overuse" else 5,
        "actualCostUsd": 0,
        "plan": plan,
    }
    if mode != "plan-no-model":
        reply["effectiveModel"] = "fixture-model"
    sys.stdout.write(json.dumps(reply))
    sys.exit(0)

probe_class = args[1] if len(args) > 1 else "missing"
expected_model = "fixture-model" if probe_class == "inference" else None
valid_call = (
    len(args) == 2
    and args[0] == "--rushdino-probe-v1"
    and request.get("task") in ("planner", "code", "test", "review")
    and request.get("requestedModel") == expected_model
    and os.environ.get("XDG_CONFIG_HOME")
    and os.environ.get("XDG_CONFIG_HOME") != os.environ.get("HOME")
    and os.environ.get("PATH") == "/usr/bin"
    and "RUSHDINO_HOME" not in os.environ
    and "RUSHDINO_PROBE_PARENT_SENTINEL" not in os.environ
)

if mode == "restart":
    # The parent server carries a sentinel secret. Reaching the crash point
    # proves the child received only its explicit reconstructed environment.
    if not valid_call:
        sys.exit(19)
    (home / "started").write_text("started", encoding="utf-8")
    deadline = time.monotonic() + 1.8
    while not (home / "release").exists() and time.monotonic() < deadline:
        time.sleep(0.01)
    (home / "finished").write_text("finished", encoding="utf-8")

if mode == "malformed" and valid_call:
    sys.stdout.write("PROBE_STDOUT_SECRET_SENTINEL")
    sys.stderr.write("PROBE_STDERR_SECRET_SENTINEL")
    sys.exit(0)

if not valid_call:
    outcome = "unknown"
elif mode == "auth":
    outcome = "auth_required"
elif mode == "denied" and probe_class == "tool":
    outcome = "blocked"
else:
    outcome = "supported"

if mode == "slow" and valid_call:
    (home / "started").write_text("started", encoding="utf-8")
    time.sleep(4)

reply = {
    "protocolVersion": 1,
    "outcome": outcome,
    "capabilities": ["planning", "code_write", "test", "review", "scope", "lifecycle"] if outcome == "supported" else [],
    "actualTokens": 1 if probe_class == "inference" else 0,
    "actualCostUsd": None if mode == "unknown-cost" and probe_class == "inference" else 0,
}
if probe_class == "inference" and outcome == "supported":
    reply["effectiveModel"] = "fixture-model"
sys.stdout.write(json.dumps(reply))
"##;

pub fn write_probe_executable(root: &Path, name: &str) -> PathBuf {
    std::fs::create_dir_all(root).unwrap();
    let path = root.join(name);
    std::fs::write(&path, FAKE_PROBE_SCRIPT).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).unwrap();
    }
    path.canonicalize().unwrap()
}

pub fn fake_probe_config(
    root: &Path,
    executable: &Path,
    account_id: &str,
    timeout_ms: u64,
) -> FakeProbeConfig {
    let home = root.join(format!("probe-home-{account_id}"));
    let config_dir = root.join(format!("probe-config-{account_id}"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&config_dir).unwrap();
    FakeProbeConfig {
        executable: executable.canonicalize().unwrap(),
        home: home.canonicalize().unwrap(),
        config_dir: config_dir.canonicalize().unwrap(),
        path: vec![PathBuf::from("/usr/bin")],
        account_id: account_id.to_owned(),
        keychain_scope: format!("fixture-{account_id}"),
        version: "1".to_owned(),
        allowed_classes: PROBE_CLASSES.to_vec(),
        timeout_ms,
        max_output_bytes: 4096,
        freshness_seconds: 60,
        setup_budget_id: "small".to_owned(),
    }
}

pub fn setup_fake_profile(config: &mut AppConfig, id: &str, probe: FakeProbeConfig) {
    let pilot = config.orchestration.pilot.as_mut().unwrap();
    let profile = PilotConnectionProfile::Fake {
        id: id.to_owned(),
        probe: Some(probe),
    };
    if let Some(current) = pilot
        .connection_profiles
        .iter_mut()
        .find(|current| current.id() == id)
    {
        *current = profile;
    } else {
        pilot.connection_profiles.push(profile);
    }
    refresh_workspace_connections(config);
}

pub fn add_unconfigured_fake(config: &mut AppConfig, id: &str) {
    config
        .orchestration
        .pilot
        .as_mut()
        .unwrap()
        .connection_profiles
        .push(PilotConnectionProfile::Fake {
            id: id.to_owned(),
            probe: None,
        });
    refresh_workspace_connections(config);
}

pub fn add_installed_unsupported_cli(config: &mut AppConfig, home: &Path) {
    let pilot = config.orchestration.pilot.as_mut().unwrap();
    let cli_home = home.join("native-home");
    std::fs::create_dir_all(&cli_home).unwrap();
    pilot
        .connection_profiles
        .push(PilotConnectionProfile::NativeCli {
            id: "native".to_owned(),
            installation_id: "native-install".to_owned(),
            executable: PathBuf::from("/usr/bin/python3").canonicalize().unwrap(),
            version_policy: rushdino_common::PilotCliVersionPolicy::Any,
            auth_mode: rushdino_common::PilotCliAuthMode::Inherited,
            home: cli_home.canonicalize().unwrap(),
            config_dir: None,
        });
    refresh_workspace_connections(config);
}

pub fn refresh_workspace_connections(config: &mut AppConfig) {
    let pilot = config.orchestration.pilot.as_mut().unwrap();
    enable_probe_scope(pilot);
    let ids = pilot
        .connection_profiles
        .iter()
        .map(|profile| profile.id().to_owned())
        .collect::<Vec<_>>();
    pilot.workspaces[0].connection_profile_ids = ids;
}

pub fn enable_probe_scope(pilot: &mut rushdino_common::PilotConfig) {
    let scope: &mut PilotScope = pilot
        .scopes
        .iter_mut()
        .find(|scope| scope.id == "local")
        .unwrap();
    for operation in [
        "probe_metadata",
        "probe_protocol",
        "probe_auth",
        "probe_inference",
        "probe_tool",
        "probe_lifecycle",
    ] {
        if !scope
            .allowed_operations
            .iter()
            .any(|value| value == operation)
        {
            scope.allowed_operations.push(operation.to_owned());
        }
    }
}

pub fn set_budget_limits(
    config: &mut AppConfig,
    max_attempts: u32,
    max_tokens: u64,
    max_wall_time_seconds: u64,
) {
    let budget = config
        .orchestration
        .pilot
        .as_mut()
        .unwrap()
        .budgets
        .iter_mut()
        .find(|budget| budget.id == "small")
        .unwrap();
    budget.max_attempts = max_attempts;
    budget.max_tokens = max_tokens;
    budget.max_wall_time_seconds = max_wall_time_seconds;
}

pub fn set_hard_cost_cap(config: &mut AppConfig, cap: f64) {
    config
        .orchestration
        .pilot
        .as_mut()
        .unwrap()
        .budgets
        .iter_mut()
        .find(|budget| budget.id == "small")
        .unwrap()
        .max_cost_usd = Some(cap);
}

pub fn probe_command(
    work_id: Option<&str>,
    version: u64,
    fingerprint: &str,
    task: ProbeTask,
    class: ProbeClass,
    requested_model: Option<&str>,
) -> Value {
    json!({
        "schemaVersion": 1,
        "commandId": uuid::Uuid::new_v4().to_string(),
        "workId": work_id,
        "expectedWorkVersion": version,
        "expectedRevisionId": null,
        "contextFingerprint": fingerprint,
        "task": task,
        "class": class,
        "requestedModel": requested_model,
    })
}

pub fn resume_command(version: u64, connection_id: &str, task: ProbeTask) -> Value {
    json!({
        "schemaVersion": 1,
        "commandId": uuid::Uuid::new_v4().to_string(),
        "operation": "resume",
        "expectedWorkVersion": version,
        "expectedRevisionId": null,
        "payload": {"preferredConnectionId": connection_id, "task": task},
    })
}

pub fn connections_path(work_id: &str, task: ProbeTask) -> String {
    format!(
        "/api/orchestration/connections?workId={work_id}&task={}",
        task.as_str()
    )
}

pub fn work_path(work_id: &str) -> String {
    format!("/api/orchestration/works/{work_id}")
}

pub fn probe_path(connection_id: &str) -> String {
    format!("/api/orchestration/connections/{connection_id}/probes")
}

pub fn connection_item<'a>(report: &'a Value, connection_id: &str) -> &'a Value {
    report["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["connectionId"] == connection_id)
        .unwrap_or_else(|| panic!("connection {connection_id:?} absent from {report}"))
}

pub fn evidence<'a>(item: &'a Value, invocation_id: &str) -> &'a Value {
    item["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["invocationId"] == invocation_id)
        .unwrap_or_else(|| panic!("invocation {invocation_id:?} absent from {item}"))
}

pub async fn wait_for_probe(
    app: axum::Router,
    work_id: &str,
    connection_id: &str,
    task: ProbeTask,
    invocation_id: &str,
) -> Value {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let (status, report) = fixture::request(
            app.clone(),
            "GET",
            &connections_path(work_id, task),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{report}");
        let item = connection_item(&report, connection_id);
        if let Some(row) = item["evidence"].as_array().unwrap().iter().find(|row| {
            row["invocationId"] == invocation_id
                && matches!(
                    row["state"].as_str(),
                    Some("completed" | "unknown" | "no_launch")
                )
        }) {
            return row.clone();
        }
        assert!(
            Instant::now() < deadline,
            "probe {invocation_id} did not finish; {item}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

pub async fn submit_work_probe(
    app: axum::Router,
    work_id: &str,
    connection_id: &str,
    task: ProbeTask,
    class: ProbeClass,
    requested_model: Option<&str>,
) -> (Value, Value, Value) {
    let (status, work) =
        fixture::request(app.clone(), "GET", &work_path(work_id), Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{work}");
    let (status, report) = fixture::request(
        app.clone(),
        "GET",
        &connections_path(work_id, task),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    let fingerprint = connection_item(&report, connection_id)["contextFingerprint"]
        .as_str()
        .unwrap();
    let command = probe_command(
        Some(work_id),
        work["workVersion"].as_u64().unwrap(),
        fingerprint,
        task,
        class,
        requested_model,
    );
    let (status, accepted) = fixture::request(
        app.clone(),
        "POST",
        &probe_path(connection_id),
        command.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    let invocation_id = accepted["invocationId"].as_str().unwrap();
    let observed = wait_for_probe(app, work_id, connection_id, task, invocation_id).await;
    (command, accepted, observed)
}

pub fn launch_count(config: &FakeProbeConfig) -> usize {
    std::fs::read_to_string(config.home.join("launches"))
        .map(|value| value.lines().count())
        .unwrap_or(0)
}

/// Launches of the fixture planner protocol, counted separately from probes.
pub fn planner_launch_count(config: &FakeProbeConfig) -> usize {
    std::fs::read_to_string(config.home.join("launches"))
        .map(|value| {
            value
                .lines()
                .filter(|line| *line == "--rushdino-plan-v1")
                .count()
        })
        .unwrap_or(0)
}

pub fn probe_launch_count(config: &FakeProbeConfig) -> usize {
    launch_count(config) - planner_launch_count(config)
}

pub struct ProbeServer {
    child: Child,
    url: String,
}

impl Drop for ProbeServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl ProbeServer {
    pub async fn start(home: &Path, mut config: AppConfig, secret: &str) -> Self {
        rushdino_common::init::ensure_rushdino_dir_at(home).unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        config.host = "127.0.0.1".to_owned();
        config.port = listener.local_addr().unwrap().port();
        config.save_to_path(&home.join("config.toml")).unwrap();
        fixture::credentials(secret)
            .save_to_path(&home.join("credentials.toml"))
            .unwrap();
        drop(listener);
        let log = std::fs::File::create(home.join(format!("server-{}.log", config.port))).unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_rushdino-server"))
            .env_clear()
            .env("HOME", home)
            .env("RUSHDINO_HOME", home)
            .env("RUSHDINO_PROBE_PARENT_SENTINEL", PARENT_SENTINEL)
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap();
        let mut server = Self {
            child,
            url: format!("http://127.0.0.1:{}", config.port),
        };
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(1))
            .build()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            assert!(
                server.child.try_wait().unwrap().is_none(),
                "probe server exited"
            );
            if client
                .get(format!("{}/healthz", server.url))
                .send()
                .await
                .is_ok()
            {
                return server;
            }
            assert!(Instant::now() < deadline, "probe server startup timed out");
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }

    pub async fn request(
        &self,
        method: &str,
        path: &str,
        body: Value,
        secret: &str,
    ) -> (u16, Value) {
        let bytes = if body.is_null() {
            Vec::new()
        } else {
            serde_json::to_vec(&body).unwrap()
        };
        let response = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap()
            .request(method.parse().unwrap(), format!("{}{path}", self.url))
            .header("content-type", "application/json")
            .header("authorization", fixture::auth(method, path, &bytes, secret))
            .body(bytes)
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        let bytes = response.bytes().await.unwrap();
        let body = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| json!({"raw": String::from_utf8_lossy(&bytes)}));
        (status, body)
    }

    /// Send a signed request whose connection may be lost (e.g. an injected crash).
    pub async fn try_request(
        &self,
        method: &str,
        path: &str,
        body: Value,
        secret: &str,
    ) -> Option<u16> {
        let bytes = serde_json::to_vec(&body).unwrap();
        reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap()
            .request(method.parse().unwrap(), format!("{}{path}", self.url))
            .header("content-type", "application/json")
            .header("authorization", fixture::auth(method, path, &bytes, secret))
            .body(bytes)
            .send()
            .await
            .ok()
            .map(|response| response.status().as_u16())
    }

    pub fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        self.child.try_wait()
    }
}

pub async fn wait_until<F, Fut>(mut predicate: F, timeout: Duration, description: &str)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let deadline = Instant::now() + timeout;
    loop {
        if predicate().await {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {description}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
