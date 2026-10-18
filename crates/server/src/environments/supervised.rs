//! Environment services as Supervisor `service` launches: one Supervisor per environment, one
//! domain per service launch, writes confined like the shell fence, loopback and HTTPS only, no
//! deadline. The Supervisor outlives the server, so a restarted server finds and stops what a
//! crash left running.
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use serde_json::{json, Value};
use tokio::net::TcpStream;

use rushdino_agent::seatbelt;
use rushdino_common::{digest::sha256_hex, init, AppError, Result};
use rushdino_security::confinement::{compile_service, Network, ServiceGrant};

use crate::commands::process::Backend;

/// Service output kept per launch; later output is discarded without stopping the service.
const OUTPUT_MAX: u64 = 64 << 20;
const STOP_BOUND: Duration = Duration::from_secs(10);
/// Environment variables passed through from the server; everything else is set explicitly.
pub(crate) const PASSED: [&str; 7] = ["PATH", "HOME", "USER", "LOGNAME", "SHELL", "LANG", "TMPDIR"];

/// The Supervisor task key of an environment.
pub(crate) fn task(id: &str) -> String {
    format!("env_{id}")
}

pub(crate) fn unavailable(backend: &Backend) -> Option<AppError> {
    (!backend.available()).then(|| AppError::Refused {
        kind: rushdino_common::error::RefusalKind::Conflict,
        code: "sandbox_unavailable",
        message: "environment services need the confined process backend \
                  (macOS 26 on Apple silicon with a signed rushdino-supervisor)"
            .into(),
    })
}

/// Where a launch's merged output lives.
pub(crate) fn log_path(backend: &Backend, id: &str, domain: &str) -> PathBuf {
    backend
        .supervisor_home(&task(id))
        .join("d")
        .join(domain)
        .join("stdout")
}

/// A fresh execution ID and 32-hex domain, persisted before the launch so a crash in between
/// still leaves a record to reap.
pub(crate) fn new_ids() -> (String, String) {
    (
        format!("exe_{}", uuid::Uuid::new_v4().simple()),
        uuid::Uuid::new_v4().simple().to_string(),
    )
}

pub(crate) struct ServiceLaunch<'a> {
    pub environment: &'a str,
    pub execution: &'a str,
    pub domain: &'a str,
    pub run: &'a str,
    pub worktree: &'a Path,
    pub env: Vec<(String, String)>,
}

/// Starts one service in a fresh domain; stdout and stderr share one log.
pub(crate) async fn start(backend: &Backend, launch: ServiceLaunch<'_>) -> Result<()> {
    let worktree = launch.worktree.canonicalize()?;
    let fence = seatbelt::Fence::for_workspace(&worktree, &init::canonical_home_dir(), &[]);
    let mut writable = vec![worktree.clone()];
    writable.extend(fence.writable.into_iter().filter(|root| *root != worktree));
    let mut protected = vec![backend.root().to_path_buf()];
    let home = init::canonical_home_dir();
    if !protected.contains(&home) {
        protected.push(home);
    }
    let (execution, domain) = (launch.execution, launch.domain);
    let policy = compile_service(&ServiceGrant {
        writable,
        protected,
        network: Network::HttpsAndLoopback,
        domain: domain.to_owned(),
    })
    .map_err(|error| AppError::Validation(format!("the worktree cannot be granted: {error}")))?;
    let mut env: serde_json::Map<String, Value> = PASSED
        .iter()
        .filter_map(|name| Some((name.to_string(), json!(std::env::var(name).ok()?))))
        .collect();
    for (name, value) in launch.env {
        env.insert(name, json!(value));
    }
    let argv = vec![
        "/bin/sh".to_owned(),
        "-c".to_owned(),
        format!("exec 2>&1\n{}", launch.run),
    ];
    let digest = sha256_hex(format!("{}\n{}", policy.profile, argv.join("\0")));
    let reply = backend
        .call_task(
            &task(launch.environment),
            json!({
                "type": "start",
                "execution": execution,
                "digest": digest,
                "domain": domain,
                "argv": argv,
                "cwd": worktree,
                "env": env,
                "service": true,
                "output_max": OUTPUT_MAX,
                "profile": policy.profile,
                "grant_sha256": policy.grant_sha256,
            }),
        )
        .await
        .map_err(|error| AppError::Agent(format!("the Supervisor is unreachable: {error}")))?;
    if let Some(error) = reply["error"].as_str() {
        return Err(AppError::Agent(format!(
            "the Supervisor refused the service: {error} {}",
            reply["detail"].as_str().unwrap_or_default()
        )));
    }
    let launch = &reply["receipt"]["launch"];
    if launch["outcome"] != "launched" {
        return Err(AppError::Validation(format!(
            "the service did not launch: {} {}",
            launch["stage"].as_str().unwrap_or_default(),
            launch["error"]
        )));
    }
    Ok(())
}

/// The Supervisor phase of an execution; `None` when the Supervisor does not know it.
async fn phase(backend: &Backend, id: &str, execution: &str) -> Result<Option<String>> {
    let reply = backend
        .call_task(&task(id), json!({"type": "status", "execution": execution}))
        .await
        .map_err(|error| AppError::Agent(format!("the Supervisor is unreachable: {error}")))?;
    if reply["error"] == "unknown-execution" {
        return Ok(None);
    }
    Ok(reply["receipt"]["phase"].as_str().map(str::to_owned))
}

/// Waits until `port` accepts connections and, with `http`, answers below 500.
pub(crate) async fn wait_ready(
    backend: &Backend,
    id: &str,
    execution: &str,
    port: u16,
    http: Option<&str>,
    timeout: Duration,
    log: &Path,
) -> Result<()> {
    let deadline = tokio::time::Instant::now() + timeout;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| AppError::Agent(e.to_string()))?;
    loop {
        match phase(backend, id, execution).await?.as_deref() {
            Some("running") => {}
            other => {
                return Err(AppError::Validation(format!(
                    "service ended ({}) before it was ready:\n{}",
                    other.unwrap_or("unknown"),
                    super::process::tail(log, 20)
                )))
            }
        }
        let accepting = TcpStream::connect(("127.0.0.1", port)).await.is_ok();
        let answered = match (accepting, http) {
            (false, _) => false,
            (true, None) => true,
            (true, Some(path)) => client
                .get(format!("http://127.0.0.1:{port}{path}"))
                .send()
                .await
                .is_ok_and(|r| r.status().as_u16() < 500),
        };
        if answered {
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(AppError::Validation(format!(
                "service did not answer on port {port} within {}s:\n{}",
                timeout.as_secs(),
                super::process::tail(log, 20)
            )));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Stops an execution's domain and waits until the Supervisor confirms it ended.
pub(crate) async fn stop(backend: &Backend, id: &str, execution: &str, reason: &str) -> Result<()> {
    let reply = backend
        .call_task(
            &task(id),
            json!({"type": "stop", "execution": execution, "reason": reason}),
        )
        .await
        .map_err(|error| AppError::Agent(format!("the Supervisor is unreachable: {error}")))?;
    if reply["error"] == "unknown-execution" {
        return Ok(());
    }
    let deadline = tokio::time::Instant::now() + STOP_BOUND;
    loop {
        match phase(backend, id, execution).await?.as_deref() {
            None | Some("stopped" | "exited" | "lost" | "launch_failed") => return Ok(()),
            _ if tokio::time::Instant::now() >= deadline => {
                return Err(AppError::Agent(format!(
                    "service execution {execution} did not stop within {}s",
                    STOP_BOUND.as_secs()
                )))
            }
            _ => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
}
