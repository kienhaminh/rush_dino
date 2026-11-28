use std::{path::Path, process::Stdio, time::Duration};

use rushdino_common::{updates::StagedUpdate, AppError, Result};
use serde_json::json;
use tokio::{
    process::{Child, Command},
    time::sleep,
};

use super::{
    await_or_cancel, read_settings,
    release::{
        automatic_candidate_allowed, install_layout_supported, jitter, maybe_stage, staged_update,
        update_failed,
    },
    shutdown_signal, sleep_until,
    staging::apply_staged,
    UpdateMode,
};

const STARTUP_DELAY: Duration = Duration::from_secs(60);
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
const CHILD_STOP_TIMEOUT: Duration = Duration::from_secs(45);
const CHILD_KILL_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy)]
pub(super) struct WatchdogPolicy {
    pub(super) startup_grace: Duration,
    pub(super) probe_interval: Duration,
    pub(super) probe_timeout: Duration,
    pub(super) failure_threshold: u32,
    pub(super) healthy_reset: Duration,
    pub(super) restart_backoff: Duration,
    pub(super) max_restarts: u32,
    pub(super) stop_grace: Duration,
}

impl Default for WatchdogPolicy {
    fn default() -> Self {
        Self {
            startup_grace: Duration::from_secs(60),
            probe_interval: Duration::from_secs(10),
            probe_timeout: Duration::from_secs(2),
            failure_threshold: 3,
            healthy_reset: Duration::from_secs(120),
            restart_backoff: Duration::from_secs(5),
            max_restarts: 3,
            stop_grace: Duration::from_secs(5),
        }
    }
}

struct Watchdog {
    policy: WatchdogPolicy,
    next_probe: tokio::time::Instant,
    endpoint: Option<String>,
    failures: u32,
    healthy_since: Option<tokio::time::Instant>,
    restarts: u32,
}

impl Watchdog {
    fn new(policy: WatchdogPolicy) -> Self {
        Self {
            policy,
            next_probe: tokio::time::Instant::now() + policy.startup_grace,
            endpoint: None,
            failures: 0,
            healthy_since: None,
            restarts: 0,
        }
    }

    fn replaced(&mut self) {
        // A new PID earns startup grace, not a new restart budget.
        self.next_probe = tokio::time::Instant::now() + self.policy.startup_grace;
        self.endpoint = None;
        self.failures = 0;
        self.healthy_since = None;
    }

    fn observed(&mut self, healthy: bool) -> bool {
        let now = tokio::time::Instant::now();
        self.next_probe = now + self.policy.probe_interval;
        if healthy {
            self.failures = 0;
            let since = self.healthy_since.get_or_insert(now);
            if now.duration_since(*since) >= self.policy.healthy_reset {
                self.restarts = 0;
            }
        } else {
            self.healthy_since = None;
            self.failures += 1;
        }
        self.failures >= self.policy.failure_threshold
    }

    fn restart_delay(&mut self) -> Result<Duration> {
        if self.restarts >= self.policy.max_restarts {
            return Err(AppError::Agent(
                "managed backend restart budget exhausted; operator repair required".into(),
            ));
        }
        let delay = self.policy.restart_backoff * (1 << self.restarts);
        self.restarts += 1;
        Ok(delay)
    }
}

pub(super) async fn probe_health(client: &reqwest::Client, url: &str, timeout: Duration) -> bool {
    tokio::time::timeout(timeout, async {
        let mut response = client.get(url).send().await.ok()?;
        if !response.status().is_success() {
            return None;
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if body.len() + chunk.len() > 16 * 1024 {
                return None;
            }
            body.extend_from_slice(&chunk);
        }
        let value: serde_json::Value = serde_json::from_slice(&body).ok()?;
        (value["status"] == "ok" && !value["update_validation"].as_bool().unwrap_or(false))
            .then_some(())
    })
    .await
    .is_ok_and(|result| result.is_some())
}

pub(super) async fn run_managed_at(
    home: &Path,
    executable: &Path,
    endpoint: impl Fn() -> Result<String>,
    policy: WatchdogPolicy,
    shutdown: impl std::future::Future<Output = ()>,
) -> Result<()> {
    tokio::pin!(shutdown);
    let client = reqwest::Client::builder()
        .timeout(policy.probe_timeout)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .map_err(|error| AppError::Agent(format!("cannot build backend health probe: {error}")))?;
    let install_supported = install_layout_supported(executable);
    if !install_supported {
        tracing::warn!(
            "automatic installation is disabled for a development or unsupported executable path"
        );
    }
    let mut child = spawn_server_at(executable, home)?;
    let mut watchdog = Watchdog::new(policy);
    let mut restart_at = None;
    let mut paused = false;
    let mut next_check = tokio::time::Instant::now() + STARTUP_DELAY;
    let mut backoff = Duration::from_secs(60);
    let mut marker_poll = tokio::time::interval(Duration::from_secs(3));
    marker_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut next_attempt = tokio::time::Instant::now();
    let mut child_check = tokio::time::interval(Duration::from_secs(1));
    child_check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            biased;
            _ = &mut shutdown => { terminate_child(&mut child, policy.stop_grace).await?; return Ok(()); }
            _ = sleep_until(restart_at.unwrap_or_else(tokio::time::Instant::now)), if restart_at.is_some() => {
                if update_failed(home) {
                    tracing::error!("managed backend restart blocked by retained update state; paused for repair");
                    paused = true;
                    restart_at = None;
                    continue;
                }
                child = spawn_server_at(executable, home)?;
                watchdog.replaced();
                restart_at = None;
            }
            _ = child_check.tick(), if restart_at.is_none() && !paused => {
                let Some(status) = child.try_wait()? else { continue; };
                if update_failed(home) {
                    return Err(AppError::Agent("managed server exited after a failed update; retained failure record and binary backup".into()));
                }
                if let Some(code) = status.code() { if code != 0 { return Err(AppError::Agent(format!("managed server exited with status {code}"))); } }
                match watchdog.restart_delay() {
                    Ok(delay) => restart_at = Some(tokio::time::Instant::now() + delay),
                    Err(error) => { tracing::error!(%error); paused = true; }
                }
            }
            _ = sleep_until(watchdog.next_probe), if restart_at.is_none() && !paused => {
                // Installation owns its child, maintenance lease and rollback decisions.
                if update_failed(home) {
                    watchdog.replaced();
                    continue;
                }
                if watchdog.endpoint.is_none() {
                    watchdog.endpoint = match endpoint() {
                        Ok(url) => Some(url),
                        Err(error) => { tracing::warn!(%error, "cannot resolve backend health endpoint"); None }
                    };
                }
                let healthy = match watchdog.endpoint.as_deref() {
                    Some(url) => tokio::select! {
                        biased;
                        _ = &mut shutdown => { terminate_child(&mut child, policy.stop_grace).await?; return Ok(()); }
                        healthy = probe_health(&client, url, policy.probe_timeout) => healthy,
                    },
                    None => false,
                };
                if watchdog.observed(healthy) && !update_failed(home) {
                    tracing::error!("managed backend is unresponsive; terminating owned child");
                    if let Err(error) = terminate_child(&mut child, policy.stop_grace).await {
                        tracing::error!(%error, "backend termination failed; paused without replacement");
                        paused = true;
                        continue;
                    }
                    match watchdog.restart_delay() {
                        Ok(delay) => restart_at = Some(tokio::time::Instant::now() + delay),
                        // Do not exit: launchd/systemd would replenish the budget.
                        Err(error) => { tracing::error!(%error); paused = true; }
                    }
                }
            }
            _ = marker_poll.tick() => {
                if home.join("updates/restart-request").exists() {
                    if let Err(error) = terminate_child(&mut child, policy.stop_grace).await {
                        tracing::error!(%error, "requested restart could not stop owned child");
                        paused = true;
                        continue;
                    }
                    let _ = tokio::fs::remove_file(home.join("updates/restart-request")).await;
                    child = spawn_server_at(executable, home)?;
                    watchdog = Watchdog::new(policy);
                    restart_at = None;
                    paused = false;
                }
                if !paused && restart_at.is_none() && home.join("updates/apply-request").exists() && install_supported && tokio::time::Instant::now() >= next_attempt && !update_failed(home) {
                    watchdog.healthy_since = None;
                    next_attempt = tokio::time::Instant::now() + Duration::from_secs(60);
                    let Some(stage_result) = await_or_cancel(maybe_stage(home, true), &mut shutdown).await else {
                        terminate_child(&mut child, policy.stop_grace).await?;
                        return Ok(());
                    };
                    if let Err(error) = stage_result { tracing::warn!(%error, "requested update check failed"); }
                    else if staged_update(home).is_none() { let _ = std::fs::remove_file(home.join("updates/apply-request")); }
                    if !update_failed(home) && staged_update(home).is_some() {
                        let previous_child = child.id();
                        let Some(result) = await_or_cancel(apply_staged(home, &mut child, true), &mut shutdown).await else {
                            terminate_child(&mut child, policy.stop_grace).await?;
                            return Ok(());
                        };
                        if child.id() != previous_child { watchdog.replaced(); }
                        if let Err(error) = result { tracing::error!(%error, "requested update failed"); }
                    }
                }
            }
            _ = sleep_until(next_check), if restart_at.is_none() && !paused => {
                let settings = match read_settings(home) {
                    Ok(settings)=>settings,
                    Err(error)=>{tracing::warn!(%error,"invalid update settings; backend remains running");next_check=tokio::time::Instant::now()+Duration::from_secs(60);continue;}
                };
                let apply = home.join("updates/apply-request").exists();
                let mode = settings.mode.unwrap_or(if install_supported { UpdateMode::Auto } else { UpdateMode::Off });
                let automatic = mode == UpdateMode::Auto;
                if mode != UpdateMode::Off {
                    watchdog.healthy_since = None;
                    let Some(stage_result) = await_or_cancel(maybe_stage(home, true), &mut shutdown).await else {
                        terminate_child(&mut child, policy.stop_grace).await?;
                        return Ok(());
                    };
                    if let Err(error) = stage_result {
                        tracing::warn!(%error, "update check failed");
                        next_check = tokio::time::Instant::now() + backoff;
                        backoff = (backoff * 2).min(CHECK_INTERVAL);
                        continue;
                    }
                }
                if install_supported && ((automatic && automatic_candidate_allowed(home)) || apply) && !update_failed(home) && staged_update(home).is_some() {
                    let previous_child = child.id();
                    let Some(result) = await_or_cancel(apply_staged(home, &mut child, apply), &mut shutdown).await else {
                        terminate_child(&mut child, policy.stop_grace).await?;
                        return Ok(());
                    };
                    if child.id() != previous_child { watchdog.replaced(); }
                    if let Err(error) = result { tracing::error!(%error, "managed update deferred or failed"); }
                }
                backoff = Duration::from_secs(60);
                let interval = if automatic && automatic_candidate_allowed(home) && !update_failed(home) { Duration::from_secs(60) } else { CHECK_INTERVAL };
                next_check = tokio::time::Instant::now() + jitter(interval);
            }
        }
    }
}

pub(super) fn spawn_validation_at(executable: &Path, home: &Path) -> Result<Child> {
    Command::new(executable)
        .args(["updates", "validate-server"])
        .env("RUSHDINO_HOME", home)
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(Into::into)
}

pub(super) async fn validate_server() -> Result<()> {
    let config = rushdino_common::AppConfig::load()?;
    let pool = rushdino_common::db::open_and_migrate(&config.db_path).await?;
    let listener = tokio::net::TcpListener::bind((config.host.as_str(), config.port)).await?;
    let _web_listener = if config.web.enabled {
        Some(tokio::net::TcpListener::bind((config.web.host.as_str(), config.web.port)).await?)
    } else {
        None
    };
    let app = axum::Router::new().route(
        "/healthz",
        axum::routing::get(|| async {
            axum::Json(
                json!({"status":"ok","version":env!("CARGO_PKG_VERSION"),"update_validation":true}),
            )
        }),
    );
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .map_err(|e| AppError::Agent(e.to_string()))?;
    pool.close().await;
    Ok(())
}

pub(super) fn health_url(config: &rushdino_common::AppConfig) -> String {
    let host = match config.host.as_str() {
        "0.0.0.0" => "127.0.0.1",
        "::" => "::1",
        other => other,
    };
    let host = if host.parse::<std::net::Ipv6Addr>().is_ok() {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    format!("http://{host}:{}/healthz", config.port)
}

pub(super) async fn wait_for_health(
    staged: &StagedUpdate,
    timeout: Duration,
    validation: bool,
    config: &rushdino_common::AppConfig,
    child: &mut Child,
) -> bool {
    let end = tokio::time::Instant::now() + timeout;
    let Ok(client) = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .redirect(reqwest::redirect::Policy::none())
        .build()
    else {
        return false;
    };
    while tokio::time::Instant::now() < end {
        if !matches!(child.try_wait(), Ok(None)) {
            return false;
        }
        if let Ok(response) = client.get(health_url(config)).send().await {
            if response.status().is_success() {
                if let Ok(value) = response.json::<serde_json::Value>().await {
                    if value["status"] == "ok"
                        && value["version"] == staged.version
                        && value["update_validation"].as_bool().unwrap_or(false) == validation
                    {
                        return true;
                    }
                }
            }
        }
        sleep(Duration::from_millis(100)).await;
    }
    false
}

pub(super) fn spawn_server_at(executable: &Path, home: &Path) -> Result<Child> {
    Command::new(executable)
        .args(["start", "--foreground"])
        .env("RUSHDINO_MANAGED_SERVICE", "1")
        .env(
            "RUSHDINO_UPDATES_INSTALLABLE",
            if install_layout_supported(executable) {
                "1"
            } else {
                "0"
            },
        )
        .env("RUSHDINO_HOME", home)
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| AppError::Agent(format!("cannot start server: {e}")))
}

pub(super) async fn stop_child(child: &mut Child) -> Result<()> {
    if terminate_child(child, CHILD_STOP_TIMEOUT).await? {
        // A forced stop is not permission to proceed with an installation.
        return Err(AppError::Agent(
            "server required forced termination after 45 seconds; update cancelled".into(),
        ));
    }
    Ok(())
}

/// Returns whether escalation was needed; only this launcher's Child is signalled.
pub(super) async fn terminate_child(child: &mut Child, grace: Duration) -> Result<bool> {
    if child.try_wait()?.is_some() {
        return Ok(false);
    }
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        unsafe {
            libc::kill(pid as i32, libc::SIGTERM);
        }
    }
    #[cfg(not(unix))]
    child.start_kill()?;
    if let Ok(status) = tokio::time::timeout(grace, child.wait()).await {
        status?;
        return Ok(false);
    }
    child.start_kill()?;
    tokio::time::timeout(CHILD_KILL_TIMEOUT, child.wait())
        .await
        .map_err(|_| {
            AppError::Agent(
                "server did not exit within 2 seconds of forced termination; refusing replacement"
                    .into(),
            )
        })??;
    Ok(true)
}
