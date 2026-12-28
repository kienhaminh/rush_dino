use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use rushdino_common::{
    updates::{self, StagedUpdate},
    AppError, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::{
    process::{Child, Command},
    task::JoinHandle,
    time::sleep,
};

use super::{
    await_or_cancel, read_settings,
    release::{
        automatic_candidate_allowed, install_layout_supported, jitter, maybe_stage, staged_update,
        update_failed,
    },
    shutdown_signal, sleep_until,
    staging::{cleanup_preflight_database, commit_staged, prepare_preflight_candidate},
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
    pub(super) budget_window: Duration,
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
            budget_window: Duration::from_secs(10 * 60),
            stop_grace: Duration::from_secs(5),
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct CrashBudgetRecord {
    #[serde(default)]
    crashes_ms: Vec<i64>,
}

fn crash_budget_path(home: &Path) -> PathBuf {
    home.join("updates/crash-budget.json")
}

fn load_pruned_crashes(home: &Path, window: Duration, now_ms: i64) -> Vec<i64> {
    let window_ms = i64::try_from(window.as_millis()).unwrap_or(i64::MAX);
    let cutoff = now_ms.saturating_sub(window_ms);
    let Ok(bytes) = std::fs::read(crash_budget_path(home)) else {
        return Vec::new();
    };
    let Ok(record) = serde_json::from_slice::<CrashBudgetRecord>(&bytes) else {
        return Vec::new();
    };
    record
        .crashes_ms
        .into_iter()
        .filter(|ts| *ts >= cutoff && *ts <= now_ms.saturating_add(1_000))
        .collect()
}

fn save_crashes(home: &Path, crashes_ms: &[i64]) {
    if updates::directory(home).is_ok() {
        let _ = updates::write_json_atomic(
            &crash_budget_path(home),
            &CrashBudgetRecord {
                crashes_ms: crashes_ms.to_vec(),
            },
        );
    }
}

fn clear_crash_budget(home: &Path) {
    let _ = std::fs::remove_file(crash_budget_path(home));
}

struct Watchdog {
    policy: WatchdogPolicy,
    next_probe: tokio::time::Instant,
    endpoint: Option<String>,
    failures: u32,
    healthy_since: Option<tokio::time::Instant>,
    restarts: u32,
    crashes_ms: Vec<i64>,
}

impl Watchdog {
    fn load(home: &Path, policy: WatchdogPolicy) -> Self {
        let now_ms = chrono::Utc::now().timestamp_millis();
        let crashes_ms = load_pruned_crashes(home, policy.budget_window, now_ms);
        let restarts = crashes_ms.len() as u32;
        Self {
            policy,
            next_probe: tokio::time::Instant::now() + policy.startup_grace,
            endpoint: None,
            failures: 0,
            healthy_since: None,
            restarts,
            crashes_ms,
        }
    }

    fn reset(home: &Path, policy: WatchdogPolicy) -> Self {
        clear_crash_budget(home);
        Self {
            policy,
            next_probe: tokio::time::Instant::now() + policy.startup_grace,
            endpoint: None,
            failures: 0,
            healthy_since: None,
            restarts: 0,
            crashes_ms: Vec::new(),
        }
    }

    fn budget_exhausted(&mut self) -> bool {
        self.prune_window(chrono::Utc::now().timestamp_millis());
        self.restarts.max(self.crashes_ms.len() as u32) >= self.policy.max_restarts
    }

    fn prune_window(&mut self, now_ms: i64) {
        let window_ms = i64::try_from(self.policy.budget_window.as_millis()).unwrap_or(i64::MAX);
        let cutoff = now_ms.saturating_sub(window_ms);
        self.crashes_ms
            .retain(|ts| *ts >= cutoff && *ts <= now_ms.saturating_add(1_000));
    }

    fn replaced(&mut self) {
        // A new PID earns startup grace, not a new restart budget.
        self.next_probe = tokio::time::Instant::now() + self.policy.startup_grace;
        self.endpoint = None;
        self.failures = 0;
        self.healthy_since = None;
    }

    fn observed(&mut self, home: &Path, healthy: bool) -> bool {
        let now = tokio::time::Instant::now();
        self.next_probe = now + self.policy.probe_interval;
        if healthy {
            self.failures = 0;
            let since = self.healthy_since.get_or_insert(now);
            if now.duration_since(*since) >= self.policy.healthy_reset {
                self.restarts = 0;
                if !self.crashes_ms.is_empty() {
                    self.crashes_ms.clear();
                }
                clear_crash_budget(home);
            }
        } else {
            self.healthy_since = None;
            self.failures += 1;
        }
        self.failures >= self.policy.failure_threshold
    }

    fn restart_delay(&mut self, home: &Path) -> Result<Duration> {
        let now_ms = chrono::Utc::now().timestamp_millis();
        self.prune_window(now_ms);
        let count = self.restarts.max(self.crashes_ms.len() as u32);
        if count >= self.policy.max_restarts {
            save_crashes(home, &self.crashes_ms);
            return Err(AppError::Agent(
                "managed backend restart budget exhausted; operator repair required".into(),
            ));
        }
        let delay = self.policy.restart_backoff * (1 << count);
        self.restarts = count + 1;
        self.crashes_ms.push(now_ms);
        save_crashes(home, &self.crashes_ms);
        Ok(delay)
    }
}

enum BackgroundTaskResult {
    StageFinished {
        explicit: bool,
        result: Result<()>,
    },
    PreflightFinished {
        generation: u64,
        result: Result<Option<(StagedUpdate, bool)>>,
    },
}

async fn await_background(
    slot: &mut Option<JoinHandle<BackgroundTaskResult>>,
) -> Option<BackgroundTaskResult> {
    match slot.as_mut() {
        Some(handle) => {
            let outcome = handle.await.ok();
            *slot = None;
            outcome
        }
        None => std::future::pending().await,
    }
}

async fn terminate_child_opt(child: &mut Option<Child>, grace: Duration) -> Result<bool> {
    if let Some(c) = child.as_mut() {
        let forced = terminate_child(c, grace).await?;
        if c.try_wait()?.is_some() {
            *child = None;
        }
        Ok(forced)
    } else {
        Ok(false)
    }
}

fn spawn_stage_task(home: &Path, explicit: bool) -> JoinHandle<BackgroundTaskResult> {
    let home = home.to_path_buf();
    tokio::spawn(async move {
        let result = maybe_stage(&home, true).await;
        BackgroundTaskResult::StageFinished { explicit, result }
    })
}

fn spawn_preflight_task(
    home: &Path,
    generation: u64,
    explicit: bool,
) -> JoinHandle<BackgroundTaskResult> {
    let home = home.to_path_buf();
    tokio::spawn(async move {
        let result = prepare_preflight_candidate(&home, explicit).await;
        BackgroundTaskResult::PreflightFinished { generation, result }
    })
}

fn schedule_next_check_delay(home: &Path, install_supported: bool) -> Duration {
    let settings = read_settings(home).unwrap_or_default();
    let mode = settings.mode.unwrap_or(if install_supported {
        UpdateMode::Auto
    } else {
        UpdateMode::Off
    });
    let interval = if mode == UpdateMode::Auto
        && install_supported
        && automatic_candidate_allowed(home)
        && !update_failed(home)
    {
        Duration::from_secs(60)
    } else {
        CHECK_INTERVAL
    };
    jitter(interval)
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
    let mut watchdog = Watchdog::load(home, policy);
    let mut paused = if watchdog.budget_exhausted() {
        tracing::error!(
            "managed backend crash budget already exhausted on startup; paused for operator"
        );
        true
    } else {
        false
    };
    let mut child = if paused {
        None
    } else {
        Some(spawn_server_at(executable, home)?)
    };
    let mut child_generation: u64 = 1;
    let mut restart_at = None;
    let mut next_check = tokio::time::Instant::now() + STARTUP_DELAY;
    let mut backoff = Duration::from_secs(60);
    let mut marker_poll = tokio::time::interval(Duration::from_secs(3));
    marker_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut next_attempt = tokio::time::Instant::now();
    let mut child_check = tokio::time::interval(Duration::from_secs(1));
    child_check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut stage_task: Option<JoinHandle<BackgroundTaskResult>> = None;
    let mut preflight_task: Option<JoinHandle<BackgroundTaskResult>> = None;

    loop {
        tokio::select! {
            biased;
            _ = &mut shutdown => {
                if let Some(handle) = stage_task.take() {
                    handle.abort();
                }
                if let Some(handle) = preflight_task.take() {
                    handle.abort();
                }
                cleanup_preflight_database(home);
                terminate_child_opt(&mut child, policy.stop_grace).await?;
                return Ok(());
            }
            _ = sleep_until(restart_at.unwrap_or_else(tokio::time::Instant::now)), if restart_at.is_some() => {
                if update_failed(home) {
                    tracing::error!("managed backend restart blocked by retained update state; paused for repair");
                    paused = true;
                    restart_at = None;
                    continue;
                }
                child = Some(spawn_server_at(executable, home)?);
                child_generation += 1;
                watchdog.replaced();
                restart_at = None;
            }
            _ = child_check.tick(), if child.is_some() && restart_at.is_none() && !paused => {
                let Some(c) = child.as_mut() else { continue; };
                let Some(status) = c.try_wait()? else { continue; };
                child = None;
                if update_failed(home) {
                    return Err(AppError::Agent("managed server exited after a failed update; retained failure record and binary backup".into()));
                }
                if let Some(code) = status.code().filter(|c| *c != 0) {
                    tracing::error!(code, "managed server exited with non-zero status");
                }
                match watchdog.restart_delay(home) {
                    Ok(delay) => restart_at = Some(tokio::time::Instant::now() + delay),
                    Err(error) => { tracing::error!(%error); paused = true; }
                }
            }
            _ = sleep_until(watchdog.next_probe), if child.is_some() && restart_at.is_none() && !paused => {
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
                        _ = &mut shutdown => {
                            if let Some(handle) = stage_task.take() {
                                handle.abort();
                            }
                            if let Some(handle) = preflight_task.take() {
                                handle.abort();
                            }
                            cleanup_preflight_database(home);
                            terminate_child_opt(&mut child, policy.stop_grace).await?;
                            return Ok(());
                        }
                        healthy = probe_health(&client, url, policy.probe_timeout) => healthy,
                    },
                    None => false,
                };
                if watchdog.observed(home, healthy) && !update_failed(home) {
                    tracing::error!("managed backend is unresponsive; terminating owned child");
                    if let Err(error) = terminate_child_opt(&mut child, policy.stop_grace).await {
                        tracing::error!(%error, "backend termination failed; paused without replacement");
                        paused = true;
                        continue;
                    }
                    match watchdog.restart_delay(home) {
                        Ok(delay) => restart_at = Some(tokio::time::Instant::now() + delay),
                        // Do not exit: launchd/systemd would replenish the budget.
                        Err(error) => { tracing::error!(%error); paused = true; }
                    }
                }
            }
            Some(BackgroundTaskResult::StageFinished { explicit, result }) = await_background(&mut stage_task) => {
                match result {
                    Err(error) => {
                        tracing::warn!(%error, explicit, "update check failed");
                        if !explicit {
                            next_check = tokio::time::Instant::now() + backoff;
                            backoff = (backoff * 2).min(CHECK_INTERVAL);
                        }
                    }
                    Ok(()) => {
                        backoff = Duration::from_secs(60);
                        if !explicit {
                            next_check = tokio::time::Instant::now() + schedule_next_check_delay(home, install_supported);
                        } else if staged_update(home).is_none() {
                            let _ = std::fs::remove_file(home.join("updates/apply-request"));
                        }
                        let mode = read_settings(home).ok().and_then(|s| s.mode).unwrap_or(if install_supported { UpdateMode::Auto } else { UpdateMode::Off });
                        let allow_auto = mode == UpdateMode::Auto && automatic_candidate_allowed(home);
                        let allow_explicit = explicit && home.join("updates/apply-request").exists();
                        if install_supported && !paused && restart_at.is_none() && child.is_some() && (allow_auto || allow_explicit) && !update_failed(home) && staged_update(home).is_some() && preflight_task.is_none() {
                            preflight_task = Some(spawn_preflight_task(home, child_generation, explicit));
                        }
                    }
                }
            }
            Some(BackgroundTaskResult::PreflightFinished { generation, result }) = await_background(&mut preflight_task) => {
                if generation != child_generation || paused || restart_at.is_some() || child.is_none() || update_failed(home) {
                    cleanup_preflight_database(home);
                    continue;
                }
                match result {
                    Ok(Some((staged, true))) => {
                        if let Some(owned) = child.as_mut() {
                            let previous_child = owned.id();
                            let api_client = match crate::api_client::ApiClient::try_new() {
                                Ok(c) => c,
                                Err(error) => {
                                    tracing::error!(%error, "cannot create API client to commit staged update");
                                    continue;
                                }
                            };
                            let Some(commit_result) = await_or_cancel(commit_staged(home, &staged, owned, &api_client), &mut shutdown).await else {
                                if let Some(handle) = stage_task.take() {
                                    handle.abort();
                                }
                                cleanup_preflight_database(home);
                                terminate_child_opt(&mut child, policy.stop_grace).await?;
                                return Ok(());
                            };
                            if owned.id() != previous_child {
                                child_generation += 1;
                                watchdog.replaced();
                            }
                            if let Err(error) = commit_result {
                                tracing::error!(%error, "managed update deferred or failed");
                            }
                        }
                    }
                    Ok(Some((_, false))) | Ok(None) => {}
                    Err(error) => tracing::error!(%error, "managed update preflight failed"),
                }
            }
            _ = marker_poll.tick() => {
                if home.join("updates/restart-request").exists() {
                    if let Some(handle) = preflight_task.take() {
                        handle.abort();
                    }
                    cleanup_preflight_database(home);
                    if let Err(error) = terminate_child_opt(&mut child, policy.stop_grace).await {
                        tracing::error!(%error, "requested restart could not stop owned child");
                        paused = true;
                        continue;
                    }
                    let _ = tokio::fs::remove_file(home.join("updates/restart-request")).await;
                    child = Some(spawn_server_at(executable, home)?);
                    child_generation += 1;
                    watchdog = Watchdog::reset(home, policy);
                    restart_at = None;
                    paused = false;
                }
                if !paused && restart_at.is_none() && child.is_some() && home.join("updates/apply-request").exists() && install_supported && tokio::time::Instant::now() >= next_attempt && !update_failed(home) && stage_task.is_none() && preflight_task.is_none() {
                    next_attempt = tokio::time::Instant::now() + Duration::from_secs(60);
                    stage_task = Some(spawn_stage_task(home, true));
                }
            }
            _ = sleep_until(next_check), if restart_at.is_none() && !paused && stage_task.is_none() && preflight_task.is_none() => {
                let settings = match read_settings(home) {
                    Ok(settings) => settings,
                    Err(error) => {
                        tracing::warn!(%error, "invalid update settings; backend remains running");
                        next_check = tokio::time::Instant::now() + Duration::from_secs(60);
                        continue;
                    }
                };
                let apply = home.join("updates/apply-request").exists();
                let mode = settings.mode.unwrap_or(if install_supported { UpdateMode::Auto } else { UpdateMode::Off });
                if mode != UpdateMode::Off || (apply && install_supported) {
                    stage_task = Some(spawn_stage_task(home, apply));
                } else {
                    next_check = tokio::time::Instant::now() + jitter(CHECK_INTERVAL);
                }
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
        // SAFETY: The unreaped Child owns this Unix PID, so it cannot be reused
        // before we wait. kill takes the PID and signal by value.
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
