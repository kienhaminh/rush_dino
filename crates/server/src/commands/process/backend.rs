//! The Supervisor backend: host and helper qualification, one verified
//! Supervisor per task, and its authenticated control channel.
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use rushdino_common::config::ProcessConfig;
use rushdino_common::digest::sha256_hex;
#[cfg(unix)]
use rushdino_supervisor::protocol;
use rushdino_supervisor::protocol::PROTOCOL;
use serde_json::{json, Value};
#[cfg(unix)]
use std::os::fd::{AsRawFd, OwnedFd};
#[cfg(windows)]
use std::os::windows::io::OwnedHandle as OwnedFd;

const READY: Duration = Duration::from_secs(5);
const CALL: Duration = Duration::from_secs(15);

#[derive(Debug, Clone)]
struct Helper {
    path: PathBuf,
    sha256: String,
    /// The confinement the helper must name in every hello.
    policy: &'static str,
}

pub(crate) struct Supervisor {
    pub(crate) home: PathBuf,
    key: Vec<u8>,
    task_id: String,
    /// The last hello reply: generation, journal state and any block.
    hello: std::sync::Mutex<Value>,
}

impl Supervisor {
    /// Whether this Supervisor's journal is verified back to `since_ms`:
    /// no fault, and its first record is no later than that time.
    pub(crate) fn journal_covers(&self, since_ms: i64) -> bool {
        let hello = self
            .hello
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        hello["journal"]["fault"].is_null()
            && hello["journal"]["sinceMs"]
                .as_i64()
                .is_some_and(|first| first <= since_ms)
    }

    pub(crate) fn hello_reply(&self) -> Value {
        self.hello
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

pub struct Backend {
    config: ProcessConfig,
    root: PathBuf,
    helper: Result<Helper, String>,
    server_gen: i64,
    supervisors: tokio::sync::Mutex<HashMap<String, Arc<Supervisor>>>,
}

fn sha256_file(path: &Path) -> Option<String> {
    std::fs::read(path).ok().map(sha256_hex)
}

fn qualified_host() -> Result<(), String> {
    if !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        return Err("the Seatbelt backend needs macOS on Apple silicon".into());
    }
    let version = std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "kern.osproductversion"])
        .output()
        .map_err(|e| e.to_string())?;
    let major: u32 = String::from_utf8_lossy(&version.stdout)
        .trim()
        .split('.')
        .next()
        .and_then(|m| m.parse().ok())
        .unwrap_or(0);
    if major < 26 {
        return Err(format!("macOS {major} is not qualified; 26 or later is"));
    }
    Ok(())
}

fn helper_path(config: &ProcessConfig) -> Result<PathBuf, String> {
    let path = match &config.supervisor_path {
        Some(path) => path.clone(),
        None => std::env::current_exe()
            .map_err(|e| e.to_string())?
            .with_file_name("rushdino-supervisor"),
    };
    if !path.is_absolute() {
        return Err("the Supervisor path must be absolute".into());
    }
    path.canonicalize()
        .map_err(|_| "the Supervisor helper is missing".to_owned())
}

fn verify_helper(config: &ProcessConfig) -> Result<Helper, String> {
    if !config.enabled {
        return Err("process execution is disabled".into());
    }
    let host = qualified_host();
    #[cfg(all(feature = "test-backend", target_os = "linux"))]
    if host.is_err() {
        if let Some(helper) = test_helper(config) {
            return Ok(helper);
        }
    }
    host?;
    let path = helper_path(config)?;
    let signed = std::process::Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict"])
        .arg(&path)
        .output()
        .map_err(|e| e.to_string())?;
    if !signed.status.success() {
        return Err("the Supervisor helper fails code signature verification".into());
    }
    let sha256 = sha256_file(&path).ok_or("the Supervisor helper is unreadable")?;
    Ok(Helper {
        path,
        sha256,
        policy: rushdino_supervisor::SEATBELT_LABEL,
    })
}

/// The unconfined test helper (ADR 0062), only in test builds on Linux and
/// only when the configured helper describes itself as that backend.
#[cfg(all(feature = "test-backend", target_os = "linux"))]
fn test_helper(config: &ProcessConfig) -> Option<Helper> {
    let path = helper_path(config).ok()?;
    let described = std::process::Command::new(&path)
        .arg("describe-backend")
        .env_clear()
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    let name = String::from_utf8_lossy(&described.stdout);
    if !described.status.success() || name.trim() != rushdino_supervisor::UNCONFINED_TEST {
        return None;
    }
    tracing::warn!(path = %path.display(), "process backend is the unconfined test helper");
    let sha256 = sha256_file(&path)?;
    Some(Helper {
        path,
        sha256,
        policy: rushdino_supervisor::UNCONFINED_TEST,
    })
}

impl Backend {
    pub fn detect(config: &ProcessConfig, data_dir: &Path) -> Self {
        let helper = verify_helper(config);
        if let Err(reason) = &helper {
            tracing::info!(reason, "process backend unavailable");
        }
        let root = data_dir
            .canonicalize()
            .unwrap_or_else(|_| data_dir.to_path_buf());
        Self {
            config: config.clone(),
            root,
            helper,
            server_gen: chrono::Utc::now().timestamp_millis(),
            supervisors: tokio::sync::Mutex::new(HashMap::new()),
        }
    }

    pub fn available(&self) -> bool {
        self.helper.is_ok()
    }

    /// The confinement executions run under, as receipts name it.
    pub(crate) fn policy(&self) -> &'static str {
        self.helper
            .as_ref()
            .map_or(rushdino_supervisor::SEATBELT_LABEL, |h| h.policy)
    }

    pub(crate) fn helper_sha256(&self) -> Option<&str> {
        self.helper.as_ref().ok().map(|h| h.sha256.as_str())
    }

    pub(crate) fn config(&self) -> &ProcessConfig {
        &self.config
    }

    /// The runtime home, canonical.
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn supervisor_root(&self) -> PathBuf {
        self.root.join("sv")
    }

    pub(crate) fn supervisor_home(&self, task_id: &str) -> PathBuf {
        let digest = sha256_hex(task_id);
        self.supervisor_root().join(&digest[..16])
    }

    /// A verified Supervisor serving `task_id`, started on first use.
    pub(crate) async fn supervisor(&self, task_id: &str) -> Result<Arc<Supervisor>, String> {
        let helper = self.helper.clone()?;
        let mut supervisors = self.supervisors.lock().await;
        if let Some(existing) = supervisors.get(task_id).cloned() {
            if self.hello(&existing, &helper).await.is_ok() {
                return Ok(existing);
            }
        }
        let home = self.supervisor_home(task_id);
        let supervisor = Arc::new(Supervisor {
            key: prepare_home(&home)?,
            home,
            task_id: task_id.to_owned(),
            hello: std::sync::Mutex::new(Value::Null),
        });
        if self.hello(&supervisor, &helper).await.is_err() {
            self.spawn(&supervisor, &helper)?;
            let started = std::time::Instant::now();
            loop {
                match self.hello(&supervisor, &helper).await {
                    Ok(()) => break,
                    Err(error) if started.elapsed() > READY => return Err(error),
                    Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
                }
            }
        }
        supervisors.insert(task_id.to_owned(), supervisor.clone());
        Ok(supervisor)
    }

    /// Spawns the helper only after its bytes still match the pin.
    fn spawn(&self, supervisor: &Supervisor, helper: &Helper) -> Result<(), String> {
        if sha256_file(&helper.path).as_deref() != Some(helper.sha256.as_str()) {
            return Err("the Supervisor helper changed since it was verified".into());
        }
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(supervisor.home.join("supervisor.log"))
            .map_err(|e| e.to_string())?;
        let mut child = std::process::Command::new(&helper.path)
            .arg("serve")
            .arg("--home")
            .arg(&supervisor.home)
            .args(["--task", &supervisor.task_id])
            .args([
                "--idle-exit-secs",
                &self.config.supervisor_idle_exit_secs.to_string(),
            ])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(log)
            .spawn()
            .map_err(|e| e.to_string())?;
        std::thread::spawn(move || child.wait());
        Ok(())
    }

    async fn hello(&self, supervisor: &Supervisor, helper: &Helper) -> Result<(), String> {
        let reply = self
            .call(supervisor, json!({"type": "hello"}), READY, None)
            .await?;
        if reply["protocol"] != PROTOCOL {
            return Err("the Supervisor speaks another protocol".into());
        }
        if reply["helper_sha256"] != helper.sha256.as_str() {
            return Err("the running Supervisor is not the verified helper".into());
        }
        if reply["backend"] != helper.policy {
            return Err("the running Supervisor provides another confinement".into());
        }
        *supervisor
            .hello
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = reply;
        Ok(())
    }

    /// One request to the Supervisor serving `task_id`, started on first use.
    pub(crate) async fn call_task(&self, task_id: &str, body: Value) -> Result<Value, String> {
        let supervisor = self.supervisor(task_id).await?;
        self.request(&supervisor, body).await
    }

    pub(crate) async fn request(
        &self,
        supervisor: &Supervisor,
        body: Value,
    ) -> Result<Value, String> {
        self.call(supervisor, body, CALL, None).await
    }

    /// A `start` that hands the Supervisor the domain end of a task channel.
    pub(crate) async fn start_with_channel(
        &self,
        supervisor: &Supervisor,
        mut body: Value,
        channel: OwnedFd,
    ) -> Result<Value, String> {
        body["channel"] = json!(true);
        self.call(supervisor, body, CALL, Some(channel)).await
    }

    async fn call(
        &self,
        supervisor: &Supervisor,
        mut body: Value,
        timeout: Duration,
        fd: Option<OwnedFd>,
    ) -> Result<Value, String> {
        body["task"] = json!(supervisor.task_id);
        body["server_gen"] = json!(self.server_gen);
        let socket = supervisor.home.join("c");
        let key = supervisor.key.clone();
        tokio::task::spawn_blocking(move || {
            #[cfg(unix)]
            {
                let raw = fd.as_ref().map(AsRawFd::as_raw_fd);
                protocol::request(&socket, &key, body, timeout, raw)
            }
            #[cfg(windows)]
            {
                let _ = (socket, key, body, timeout, fd);
                Err::<Value, _>(std::io::Error::new(
                    std::io::ErrorKind::Unsupported,
                    "confined process backend unavailable on Windows",
                ))
            }
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
    }
}

/// Creates the private Supervisor home and its task key once.
fn prepare_home(home: &Path) -> Result<Vec<u8>, String> {
    #[cfg(unix)]
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let mut directory = std::fs::DirBuilder::new();
    directory.recursive(true);
    #[cfg(unix)]
    directory.mode(0o700);
    directory.create(home).map_err(|e| e.to_string())?;
    let path = home.join("supervisor.key");
    if let Ok(key) = std::fs::read(&path) {
        if key.len() == 32 {
            return Ok(key);
        }
    }
    let key: Vec<u8> = [uuid::Uuid::new_v4(), uuid::Uuid::new_v4()]
        .iter()
        .flat_map(|id| *id.as_bytes())
        .collect();
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(&path).map_err(|e| e.to_string())?;
    std::io::Write::write_all(&mut file, &key).map_err(|e| e.to_string())?;
    Ok(key)
}

#[cfg(test)]
#[path = "backend_tests.rs"]
mod tests;
