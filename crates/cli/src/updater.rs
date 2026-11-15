use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use clap::{Subcommand, ValueEnum};
use rushdino_common::{
    init,
    updates::{self, StagedUpdate},
    AppError, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::{
    process::{Child, Command},
    time::sleep,
};

const STARTUP_DELAY: Duration = Duration::from_secs(60);
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
const CHILD_STOP_TIMEOUT: Duration = Duration::from_secs(45);
const CHILD_KILL_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy)]
struct WatchdogPolicy {
    startup_grace: Duration,
    probe_interval: Duration,
    probe_timeout: Duration,
    failure_threshold: u32,
    healthy_reset: Duration,
    restart_backoff: Duration,
    max_restarts: u32,
    stop_grace: Duration,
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

async fn probe_health(client: &reqwest::Client, url: &str, timeout: Duration) -> bool {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum UpdateMode {
    Off,
    Download,
    Auto,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Settings {
    mode: Option<UpdateMode>,
}

#[derive(Debug, Subcommand)]
pub enum UpdateAction {
    Status,
    Mode {
        mode: UpdateMode,
    },
    Check,
    Apply,
    /// Retry a failed version after correcting its reported problem
    Retry,
    #[command(hide = true)]
    ValidateServer,
    #[command(hide = true)]
    Probe {
        #[arg(long)]
        database: PathBuf,
    },
}

pub async fn execute(action: UpdateAction) -> Result<()> {
    if std::env::var_os(rushdino_agent::caller_tokens::CALLER_TOKEN_ENV).is_some()
        && !matches!(&action, UpdateAction::Status)
    {
        return Err(AppError::Validation(
            "updates can only be managed by the local operator".into(),
        ));
    }
    let home = init::default_home_dir();
    match action {
        UpdateAction::ValidateServer => return validate_server().await,
        UpdateAction::Status => {
            let settings = read_settings(&home)?;
            let staged = staged_update(&home);
            println!(
                "installation supported by this executable: {}",
                install_layout_supported(&binary_path()?)
            );
            println!(
                "mode: {}",
                settings
                    .mode
                    .map(|mode| mode.as_str())
                    .unwrap_or("auto (managed release installations only)")
            );
            for name in ["check.json", "last-update.json", "installing.json"] {
                if let Ok(contents) = std::fs::read_to_string(home.join("updates").join(name)) {
                    println!("{name}: {}", contents.trim());
                }
            }
            if let Some(update) = staged {
                println!("staged: {} ({})", update.version, update.path.display());
            }
            if let Ok(failure) = std::fs::read_to_string(home.join("updates/failure.json")) {
                println!("last failure: {}", failure.trim());
            }
        }
        UpdateAction::Mode { mode } => {
            write_settings(&home, Settings { mode: Some(mode) })?;
            println!("Update mode set to {}", mode.as_str());
        }
        UpdateAction::Check => match updates::stage_latest(&home).await? {
            Some(update) => {
                persist_staged(&home, &update)?;
                println!("Staged version {}", update.version)
            }
            None => println!("No newer stable release is available"),
        },
        UpdateAction::Retry => {
            if home.join("updates/installing.json").exists() {
                return Err(AppError::Validation(
                    "an interrupted installation needs repair before retrying".into(),
                ));
            }
            let _ = std::fs::remove_file(home.join("updates/failure.json"));
            request_apply().await?;
        }
        UpdateAction::Apply => {
            request_apply().await?;
        }
        UpdateAction::Probe { database } => {
            let _config = rushdino_common::AppConfig::load()?;
            let pool = rushdino_common::db::open_and_migrate(&database).await?;
            let result: String = sqlx::query_scalar("PRAGMA quick_check")
                .fetch_one(&pool)
                .await
                .map_err(|e| AppError::Agent(format!("database preflight failed: {e}")))?;
            pool.close().await;
            if result != "ok" {
                return Err(AppError::Validation(format!(
                    "database preflight failed: {result}"
                )));
            }
        }
    }
    Ok(())
}

impl UpdateMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Download => "download",
            Self::Auto => "auto",
        }
    }
}

/// Entry point of the installed native service; it keeps the server running and applies updates.
pub async fn run_managed() -> Result<()> {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .try_init();
    let home = init::default_home_dir();
    updates::directory(&home)?;
    if std::env::var_os(rushdino_agent::caller_tokens::CALLER_TOKEN_ENV).is_some() {
        return Err(AppError::Validation(
            "only the local operator may start the managed service".into(),
        ));
    }
    let _lock = acquire_lock(&home)?;
    if home.join("updates/installing.json").exists() {
        tracing::error!("unfinished update: service paused for repair; inspect rushdino updates status and retained backups");
        shutdown_signal().await;
        return Ok(());
    }
    run_managed_at(
        &home,
        &binary_path()?,
        || Ok(health_url(&rushdino_common::AppConfig::load()?)),
        WatchdogPolicy::default(),
        shutdown_signal(),
    )
    .await
}

async fn run_managed_at(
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

async fn shutdown_signal() {
    #[cfg(unix)]
    if let Ok(mut signal) =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        tokio::select! { _=signal.recv()=>{}, _=tokio::signal::ctrl_c()=>{} }
        return;
    }
    let _ = tokio::signal::ctrl_c().await;
}

async fn await_or_cancel<F: std::future::Future>(
    future: F,
    shutdown: impl std::future::Future<Output = ()>,
) -> Option<F::Output> {
    tokio::select! { biased; _=shutdown=>None, result=future=>Some(result) }
}

async fn request_apply() -> Result<()> {
    let response = crate::api_client::ApiClient::try_new()?
        .post("/api/version/upgrade", json!({}))
        .await?;
    println!("{}", response);
    Ok(())
}

fn jitter(interval: Duration) -> Duration {
    let bound = (interval.as_secs() / 10).max(1);
    let delta = rand::random::<u64>() % (bound * 2 + 1);
    Duration::from_secs(
        interval
            .as_secs()
            .saturating_sub(bound)
            .saturating_add(delta),
    )
}

fn install_layout_supported(exe: &Path) -> bool {
    !cfg!(debug_assertions) && install_location_supported(exe, dirs::home_dir().as_deref())
}

fn install_location_supported(exe: &Path, home: Option<&Path>) -> bool {
    if exe.file_name().is_none_or(|name| name != "rushdino") {
        return false;
    }
    let Some(parent) = exe.parent() else {
        return false;
    };
    parent == Path::new("/usr/local/bin")
        || home.is_some_and(|home| parent == home.join(".local/bin"))
}

async fn maybe_stage(home: &Path, should_check: bool) -> Result<()> {
    if !should_check
        || (staged_update(home).is_some()
            && !update_failed(home)
            && automatic_candidate_allowed(home))
    {
        return Ok(());
    }
    let active = active_version()
        .await
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").into());
    let result = updates::stage_latest_for(home, &active).await;
    write_json_atomic(
        &home.join("updates/check.json"),
        &json!({"at":chrono::Utc::now().to_rfc3339(),"error":result.as_ref().err().map(ToString::to_string)}),
    )?;
    if let Some(staged) = result? {
        let failed_version = std::fs::read(home.join("updates/failure.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .and_then(|value| value["version"].as_str().map(str::to_owned));
        if failed_version
            .as_deref()
            .is_some_and(|failed| !version_at_least(failed, &staged.version))
        {
            let _ = std::fs::remove_file(home.join("updates/failure.json"));
        }
        if active_version()
            .await
            .is_some_and(|active| version_at_least(&active, &staged.version))
        {
            let _ = std::fs::remove_file(home.join("updates/staged.json"));
            return Ok(());
        }
        persist_staged(home, &staged)?;
        tracing::info!(version=%staged.version, "update staged");
    }
    Ok(())
}

async fn active_version() -> Option<String> {
    let client = crate::api_client::ApiClient::try_new().ok()?;
    tokio::time::timeout(Duration::from_secs(2), client.get("/healthz"))
        .await
        .ok()?
        .ok()?
        .get("version")?
        .as_str()
        .map(str::to_owned)
}

fn version_at_least(active: &str, candidate: &str) -> bool {
    match (
        semver::Version::parse(active.trim_start_matches('v')),
        semver::Version::parse(candidate.trim_start_matches('v')),
    ) {
        (Ok(active), Ok(candidate)) => active >= candidate,
        _ => false,
    }
}

fn binary_path() -> Result<PathBuf> {
    static PATH: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    if let Some(path) = PATH.get() {
        return Ok(path.clone());
    }
    let path = std::env::current_exe()?.canonicalize()?;
    let _ = PATH.set(path.clone());
    Ok(path)
}

fn persist_staged(home: &Path, staged: &StagedUpdate) -> Result<()> {
    updates::directory(home)?;
    let path = home.join("updates/staged.json");
    let temp = home.join(format!(
        "updates/.staged-{:032x}.tmp",
        rand::random::<u128>()
    ));
    std::fs::write(
        &temp,
        serde_json::to_vec(staged).map_err(|e| AppError::Agent(e.to_string()))?,
    )?;
    std::fs::rename(temp, path)?;
    Ok(())
}

async fn apply_staged(home: &Path, child: &mut Child, explicit: bool) -> Result<()> {
    if !explicit
        && read_settings(home)?
            .mode
            .is_some_and(|mode| mode != UpdateMode::Auto)
    {
        return Ok(());
    }
    let Some(staged) = staged_update(home) else {
        return Ok(());
    };
    if active_version()
        .await
        .is_some_and(|active| version_at_least(&active, &staged.version))
    {
        let _ = tokio::fs::remove_file(home.join("updates/staged.json")).await;
        let _ = tokio::fs::remove_file(home.join("updates/apply-request")).await;
        return Ok(());
    }
    updates::verify_staged(&staged)?;
    let backup_db = snapshot_database(home).await?;
    if !probe_candidate(&staged, &backup_db).await? {
        record_failure(
            home,
            &staged.version,
            "candidate failed configuration/database preflight",
        )?;
        return Err(AppError::Validation(
            "candidate failed its configuration and database preflight".into(),
        ));
    }
    let client = crate::api_client::ApiClient::try_new()?;
    let prepared = tokio::time::timeout(
        Duration::from_secs(10),
        client.post("/api/version/prepare", json!({})),
    )
    .await
    .map_err(|_| AppError::Agent("update prepare timed out".into()))??;
    if prepared.get("ready").and_then(|v| v.as_bool()) != Some(true) {
        return Ok(());
    }
    if let Err(error) = stop_child(child).await {
        let _ = client.post("/api/version/cancel", json!({})).await;
        return Err(error);
    }
    install_and_restart(home, &staged, child).await
}

async fn snapshot_database(home: &Path) -> Result<PathBuf> {
    snapshot_database_at(
        &home.join("updates/preflight.db"),
        &rushdino_common::AppConfig::load()?.db_path,
    )
    .await
}

async fn snapshot_database_at(path: &Path, database: &Path) -> Result<PathBuf> {
    use sqlx::Connection;
    for suffix in ["", "-wal", "-shm"] {
        let mut file = path.as_os_str().to_os_string();
        file.push(suffix);
        match std::fs::remove_file(PathBuf::from(file)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(database);
    let mut connection = sqlx::SqliteConnection::connect_with(&options)
        .await
        .map_err(|e| AppError::Agent(format!("cannot open database for update preflight: {e}")))?;
    sqlx::query("VACUUM INTO ?")
        .bind(path.to_string_lossy().as_ref())
        .execute(&mut connection)
        .await
        .map_err(|e| {
            AppError::Agent(format!(
                "cannot snapshot database for update preflight: {e}"
            ))
        })?;
    connection
        .close()
        .await
        .map_err(|e| AppError::Agent(e.to_string()))?;
    Ok(path.to_path_buf())
}

async fn probe_candidate(staged: &StagedUpdate, database: &Path) -> Result<bool> {
    let output = tokio::time::timeout(
        Duration::from_secs(30),
        Command::new(&staged.path)
            .args(["updates", "probe", "--database"])
            .arg(database)
            .env("RUSHDINO_HOME", init::default_home_dir())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| AppError::Agent("update preflight exceeded 30 seconds".into()))?
    .map_err(|e| AppError::Agent(format!("cannot run update preflight: {e}")))?;
    Ok(output.status.success())
}

#[derive(Debug, Serialize, Deserialize)]
struct InstallBackup {
    executable: PathBuf,
    binary_backup: PathBuf,
    database: PathBuf,
    database_backup: PathBuf,
    phase: String,
    version: String,
}

async fn install_and_restart(home: &Path, staged: &StagedUpdate, child: &mut Child) -> Result<()> {
    install_and_restart_at(
        home,
        staged,
        child,
        &binary_path()?,
        &rushdino_common::AppConfig::load()?,
    )
    .await
}

async fn install_and_restart_at(
    home: &Path,
    staged: &StagedUpdate,
    child: &mut Child,
    executable: &Path,
    config: &rushdino_common::AppConfig,
) -> Result<()> {
    // This snapshot is taken after the old child exits; the preflight snapshot may be stale.
    let database_backup =
        snapshot_database_at(&home.join("updates/rollback.db"), &config.db_path).await?;
    let backup = InstallBackup {
        binary_backup: home.join("updates/rushdino-previous"),
        executable: executable.to_path_buf(),
        database: config.db_path.clone(),
        database_backup,
        phase: "validating".into(),
        version: staged.version.clone(),
    };
    let result = prepare_install(home, staged, &backup);
    if let Err(error) = result {
        *child = spawn_server_at(executable, home)?;
        return Err(error);
    }
    let validation = async {
        replace_from(&staged.path, &backup.executable)?;
        *child = spawn_validation_at(executable, home)?;
        if !wait_for_health(staged, Duration::from_secs(45), true, config, child).await {
            return Err(AppError::Agent(
                "candidate failed validation health check".into(),
            ));
        }
        stop_child(child).await?;
        Ok::<(), AppError>(())
    }
    .await;
    if let Err(error) = validation {
        // Restore only before activation: the validation child never starts workers or accepts work.
        stop_child(child).await?;
        restore_install(&backup)?;
        clear_database_lease(&backup.database).await?;
        record_failure(home, &staged.version, &error.to_string())?;
        std::fs::remove_file(home.join("updates/installing.json"))?;
        *child = spawn_server_at(executable, home)?;
        return Err(error);
    }
    let mut backup = backup;
    backup.phase = "activating".into();
    write_json_atomic(&home.join("updates/installing.json"), &backup)?;
    clear_database_lease(&backup.database).await?;
    *child = spawn_server_at(executable, home)?;
    if !wait_for_health(staged, Duration::from_secs(45), false, config, child).await {
        record_failure(
            home,
            &staged.version,
            "activation health failed; database may have new work, automatic rollback refused",
        )?;
        return Err(AppError::Agent(
            "new server failed activation; retained database and binary backups for repair".into(),
        ));
    }
    for name in [
        "failure.json",
        "installing.json",
        "apply-request",
        "staged.json",
    ] {
        let _ = std::fs::remove_file(home.join("updates").join(name));
    }
    write_json_atomic(
        &home.join("updates/last-update.json"),
        &json!({"version":staged.version,"status":"active","at":chrono::Utc::now().to_rfc3339()}),
    )?;
    Ok(())
}

fn prepare_install(home: &Path, staged: &StagedUpdate, backup: &InstallBackup) -> Result<()> {
    updates::verify_staged(staged)?;
    std::fs::copy(&backup.executable, &backup.binary_backup)?;
    write_json_atomic(&home.join("updates/installing.json"), backup)
}

fn replace_from(source: &Path, target: &Path) -> Result<()> {
    let tmp = target.with_extension(format!("update-{:032x}", rand::random::<u128>()));
    let result = (|| {
        std::fs::copy(source, &tmp)?;
        sync_existing_file(&tmp)?;
        std::fs::rename(&tmp, target)?;
        Ok::<(), std::io::Error>(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result.map_err(Into::into)
}

fn sync_existing_file(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    let file = std::fs::File::open(path)?;
    #[cfg(windows)]
    let file = std::fs::OpenOptions::new().write(true).open(path)?;
    file.sync_all()
}

fn restore_install(backup: &InstallBackup) -> Result<()> {
    if backup.phase != "validating" {
        return Err(AppError::Validation(
            "automatic database rollback after activation is refused".into(),
        ));
    }
    replace_from(&backup.binary_backup, &backup.executable)?;
    for suffix in ["-wal", "-shm"] {
        let mut path = backup.database.as_os_str().to_os_string();
        path.push(suffix);
        match std::fs::remove_file(PathBuf::from(path)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    replace_from(&backup.database_backup, &backup.database)
}

fn write_json_atomic(path: &Path, value: &impl Serialize) -> Result<()> {
    let temporary = path.with_extension(format!("{:032x}.tmp", rand::random::<u128>()));
    let bytes = serde_json::to_vec(value).map_err(|e| AppError::Agent(e.to_string()))?;
    let mut file = std::fs::File::create(&temporary)?;
    std::io::Write::write_all(&mut file, &bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&temporary, path)?;
    Ok(())
}

fn record_failure(home: &Path, version: &str, message: &str) -> Result<()> {
    write_json_atomic(
        &home.join("updates/failure.json"),
        &json!({"version":version,"message":message,"at":chrono::Utc::now().to_rfc3339()}),
    )
}

async fn clear_database_lease(path: &Path) -> Result<()> {
    use sqlx::Connection;
    let mut connection = sqlx::SqliteConnection::connect_with(
        &sqlx::sqlite::SqliteConnectOptions::new().filename(path),
    )
    .await?;
    sqlx::query("DELETE FROM update_maintenance")
        .execute(&mut connection)
        .await?;
    connection.close().await?;
    Ok(())
}

fn spawn_validation_at(executable: &Path, home: &Path) -> Result<Child> {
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

async fn validate_server() -> Result<()> {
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

fn automatic_candidate_allowed(home: &Path) -> bool {
    staged_update(home).is_some_and(|staged| {
        !rushdino_common::release_check::load_skipped_versions(home).contains(&staged.version)
    })
}

fn update_failed(home: &Path) -> bool {
    home.join("updates/failure.json").exists() || home.join("updates/installing.json").exists()
}

fn health_url(config: &rushdino_common::AppConfig) -> String {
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

async fn wait_for_health(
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

fn spawn_server_at(executable: &Path, home: &Path) -> Result<Child> {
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

async fn stop_child(child: &mut Child) -> Result<()> {
    if terminate_child(child, CHILD_STOP_TIMEOUT).await? {
        // A forced stop is not permission to proceed with an installation.
        return Err(AppError::Agent(
            "server required forced termination after 45 seconds; update cancelled".into(),
        ));
    }
    Ok(())
}

/// Returns whether escalation was needed; only this launcher's Child is signalled.
async fn terminate_child(child: &mut Child, grace: Duration) -> Result<bool> {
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

async fn sleep_until(instant: tokio::time::Instant) {
    tokio::time::sleep_until(instant).await;
}

fn settings_path(home: &Path) -> PathBuf {
    home.join("updates/settings.json")
}
fn read_settings(home: &Path) -> Result<Settings> {
    let path = settings_path(home);
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| AppError::Validation(format!("invalid update settings: {e}"))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(e) => Err(e.into()),
    }
}
fn write_settings(home: &Path, settings: Settings) -> Result<()> {
    updates::directory(home)?;
    let bytes = serde_json::to_vec_pretty(&settings).map_err(|e| AppError::Agent(e.to_string()))?;
    let path = settings_path(home);
    let tmp = path.with_extension(format!("{:032x}.tmp", rand::random::<u128>()));
    std::fs::write(&tmp, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(tmp, path)?;
    Ok(())
}
fn staged_update(home: &Path) -> Option<StagedUpdate> {
    let bytes = std::fs::read(home.join("updates/staged.json")).ok()?;
    let staged: StagedUpdate = serde_json::from_slice(&bytes).ok()?;
    staged.path.is_file().then_some(staged)
}

fn acquire_lock(home: &Path) -> Result<std::fs::File> {
    updates::directory(home)?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(home.join("updates/manager.lock"))?;
    file.try_lock().map_err(|error| {
        AppError::Validation(format!("cannot acquire managed launcher lock: {error}"))
    })?;
    Ok(file)
}

#[cfg(test)]
#[path = "updater_tests.rs"]
mod tests;
