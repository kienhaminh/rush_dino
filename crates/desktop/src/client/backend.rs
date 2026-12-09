use std::io::Read as _;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

fn shared_http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .build()
            .expect("failed to build shared backend HTTP client")
    })
}

use anyhow::{Context, Result, bail};

use crate::client::credential::Credential;
use crate::client::pairing;
use crate::client::signer::Signer;
use crate::models::HealthResponse;

/// The API generation this desktop speaks: 2 signs remote requests with its own device key.
pub const DESKTOP_API_VERSION: u32 = 2;

const MAX_STDERR_BYTES: usize = 4096;
const LOCAL_HEALTH_TIMEOUT: Duration = Duration::from_millis(500);
const REMOTE_HEALTH_TIMEOUT: Duration = Duration::from_millis(3000);
/// The server binary's file name: `rushdino`, or `rushdino.exe` on Windows, where the desktop
/// ships beside it.
pub const SERVER_BINARY_NAME: &str = if cfg!(windows) {
    "rushdino.exe"
} else {
    "rushdino"
};
/// Opts the launched server into watching its stdin as the desktop's lifeline.
const PARENT_LIFELINE_ENV: &str = "RUSHDINO_PARENT_LIFELINE";

/// Supervises the `rushdino` server process (`rushdino start --foreground`) or connects to
/// an externally managed server when `RUSHDINO_URL` is set.
#[derive(Debug)]
pub struct BackendProcess {
    pub base_url: String,
    pub credential: Credential,
    child: Option<Child>,
}

impl BackendProcess {
    pub fn env_override() -> Option<(String, String)> {
        let url = std::env::var("RUSHDINO_URL").ok()?;
        let trimmed = url.trim();
        if trimmed.is_empty() {
            return None;
        }
        let base_url = trimmed.trim_end_matches('/').to_owned();
        let secret_hex = std::env::var("RUSH_DINO_API_SECRET").unwrap_or_default();
        Some((base_url, secret_hex))
    }

    /// Connects to a remote or externally managed RushDino server over HTTP(S), checks that
    /// the two speak a common API, and verifies the credential with one signed request.
    pub async fn connect_remote(
        base_url: &str,
        credential: Credential,
    ) -> Result<(Self, HealthResponse)> {
        let base_url = base_url.trim().trim_end_matches('/').to_owned();
        let health = Self::wait_until_remote_healthy(&base_url).await?;
        check_server_compat(&health, credential.is_device()).map_err(|err| anyhow::anyhow!(err))?;
        Self::verify_remote_auth(&base_url, &credential).await?;
        Ok((
            Self {
                base_url,
                credential,
                child: None,
            },
            health,
        ))
    }

    /// Spawns a managed `rushdino start --foreground` child process on a free API port.
    pub async fn start() -> Result<(Self, HealthResponse)> {
        let bin = Self::resolve_server_binary()?;
        let port = Self::free_port()?;
        let base_url = format!("http://127.0.0.1:{port}");
        let secret_hex = Signer::random_secret_hex();

        let mut cmd = Self::server_command(&bin, port, &secret_hex);
        let mut child = cmd
            .spawn()
            .with_context(|| format!("failed to spawn rushdino binary at {}", bin.display()))?;
        let stderr_tail = Arc::new(Mutex::new(String::new()));
        if let Some(stderr) = child.stderr.take() {
            spawn_stderr_collector(stderr, Arc::clone(&stderr_tail));
        }

        let credential =
            Credential::operator_hex(&secret_hex).map_err(|err| anyhow::anyhow!(err))?;
        let mut process = Self {
            base_url: base_url.clone(),
            credential,
            child: Some(child),
        };

        match Self::wait_until_healthy(&base_url, process.child.as_mut(), Some(&stderr_tail)).await
        {
            Ok(health) => Ok((process, health)),
            Err(err) => {
                process.stop();
                Err(err)
            }
        }
    }

    /// The `rushdino start --foreground` launch. The server gets a lifeline on stdin: the
    /// write end stays in the `Child` for the desktop's whole life, so the server shuts down
    /// once it closes, however the desktop ended (quit, signal, kill or crash).
    pub fn server_command(bin: &Path, port: u16, secret_hex: &str) -> Command {
        let mut cmd = Command::new(bin);
        cmd.args(["start", "--foreground"]);
        if let Some(home) = dirs::home_dir() {
            cmd.current_dir(home);
        }
        cmd.env("RUSHDINO_HOST", "127.0.0.1");
        cmd.env("RUSHDINO_PORT", port.to_string());
        cmd.env("RUSH_DINO_API_SECRET", secret_hex);
        cmd.env(PARENT_LIFELINE_ENV, "1");
        if std::env::var_os("RUST_LOG").is_none() {
            cmd.env("RUST_LOG", "info");
        }
        cmd.stdin(Stdio::piped());
        cmd.stdout(Stdio::null());
        cmd.stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            // CREATE_NO_WINDOW: the server runs without a console window of its own.
            cmd.creation_flags(0x0800_0000);
        }
        cmd
    }

    /// Gracefully terminates any spawned child process.
    pub fn stop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        if let Ok(Some(_)) = child.try_wait() {
            return;
        }
        #[cfg(unix)]
        {
            let pid = child.id().to_string();
            let _ = Command::new("kill")
                .args(["-TERM", &pid])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            for _ in 0..20 {
                match child.try_wait() {
                    Ok(Some(_)) => return,
                    Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                    Err(_) => break,
                }
            }
        }
        let _ = child.kill();
        let _ = child.wait();
    }

    async fn wait_until_remote_healthy(base_url: &str) -> Result<HealthResponse> {
        let client = shared_http_client();
        let health_url = format!("{base_url}/healthz");
        let mut last_err = String::new();

        for attempt in 0..6 {
            match client
                .get(&health_url)
                .timeout(REMOTE_HEALTH_TIMEOUT)
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => {
                    if let Ok(health) = resp.json::<HealthResponse>().await {
                        return Ok(health);
                    }
                    last_err =
                        format!("Server at {health_url} returned an unreadable health payload.");
                }
                Ok(resp) if resp.status() == reqwest::StatusCode::FORBIDDEN => {
                    bail!(
                        "{}",
                        pairing::format_connection_error(
                            base_url,
                            "HTTP 403 tailscale funnel blocked"
                        )
                    );
                }
                Ok(resp) => {
                    last_err = format!(
                        "Server returned HTTP {} at {health_url}.",
                        resp.status().as_u16()
                    );
                }
                Err(err) => {
                    last_err = pairing::format_connection_error(base_url, &err.to_string());
                }
            }
            if attempt < 5 {
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }

        bail!("{last_err}")
    }

    async fn verify_remote_auth(base_url: &str, credential: &Credential) -> Result<()> {
        let client = shared_http_client();
        let auth = credential.authorization("GET", "/api/config", b"");
        let resp = client
            .get(format!("{base_url}/api/config"))
            .timeout(Duration::from_secs(5))
            .header(reqwest::header::AUTHORIZATION, auth)
            .send()
            .await
            .map_err(|err| {
                anyhow::anyhow!(pairing::format_connection_error(base_url, &err.to_string()))
            })?;

        let status = resp.status();
        if status.is_success() {
            return Ok(());
        }
        let body = resp.text().await.unwrap_or_default();
        bail!(
            "{}",
            pairing::format_connection_error(
                base_url,
                &format!("HTTP {}: {}", status.as_u16(), body.trim())
            )
        )
    }

    async fn wait_until_healthy(
        base_url: &str,
        mut child: Option<&mut Child>,
        stderr_tail: Option<&Arc<Mutex<String>>>,
    ) -> Result<HealthResponse> {
        let client = shared_http_client();
        let health_url = format!("{base_url}/healthz");

        for _ in 0..80 {
            if let Ok(resp) = client
                .get(&health_url)
                .timeout(LOCAL_HEALTH_TIMEOUT)
                .send()
                .await
                && resp.status().is_success()
                && let Ok(health) = resp.json::<HealthResponse>().await
            {
                return Ok(health);
            }
            if let Some(ref mut proc) = child
                && let Ok(Some(status)) = proc.try_wait()
            {
                let tail = read_stderr_tail(stderr_tail);
                if tail.is_empty() {
                    bail!("rushdino exited early with status {status}");
                }
                bail!("rushdino exited early with status {status}: {tail}");
            }
            tokio::time::sleep(Duration::from_millis(125)).await;
        }

        let tail = read_stderr_tail(stderr_tail);
        if tail.is_empty() {
            bail!("rushdino did not become healthy in time at {health_url}");
        }
        bail!("rushdino did not become healthy in time at {health_url}: {tail}")
    }

    pub fn free_port() -> Result<u16> {
        let listener =
            TcpListener::bind("127.0.0.1:0").context("could not bind ephemeral loopback port")?;
        let port = listener
            .local_addr()
            .context("could not inspect bound ephemeral port")?
            .port();
        Ok(port)
    }

    /// Locates the `rushdino` server binary:
    /// 1. `RUSHDINO_SERVER_BIN` env override
    /// 2. `.app/Contents/Resources/rushdino` relative to current executable (macOS bundle)
    /// 3. Sibling server binary next to current executable (Windows package; excluding self)
    /// 4. The server binary on `PATH` (excluding self)
    pub fn resolve_server_binary() -> Result<PathBuf> {
        let own_exe = std::env::current_exe().ok();
        let env_override = std::env::var_os("RUSHDINO_SERVER_BIN")
            .map(PathBuf::from)
            .filter(|p| !p.as_os_str().is_empty());
        let path_env = std::env::var_os("PATH");
        Self::resolve_server_binary_from(env_override, own_exe.as_deref(), path_env.as_deref())
    }

    pub fn resolve_server_binary_from(
        env_override: Option<PathBuf>,
        own_exe: Option<&Path>,
        path_env: Option<&std::ffi::OsStr>,
    ) -> Result<PathBuf> {
        if let Some(override_path) = env_override {
            if is_executable_file(&override_path) {
                return Ok(override_path);
            }
            bail!(
                "RUSHDINO_SERVER_BIN does not point to an executable file: {}",
                override_path.display()
            );
        }

        let mut candidates = Vec::new();
        if let Some(exe) = own_exe
            && let Some(parent) = exe.parent()
        {
            if let Some(contents_dir) = parent.parent() {
                candidates.push(contents_dir.join("Resources").join(SERVER_BINARY_NAME));
            }
            candidates.push(parent.join(SERVER_BINARY_NAME));
        }
        if let Some(paths) = path_env {
            for dir in std::env::split_paths(paths) {
                candidates.push(dir.join(SERVER_BINARY_NAME));
            }
        }

        for candidate in candidates {
            if is_executable_file(&candidate) && !is_same_executable(&candidate, own_exe) {
                return Ok(candidate);
            }
        }

        bail!("rushdino binary not found (set RUSHDINO_SERVER_BIN)")
    }
}

/// Refuses a server that needs a newer desktop, and a server from before device keys when this
/// desktop signs with one.
pub fn check_server_compat(health: &HealthResponse, uses_device_key: bool) -> Result<(), String> {
    if health
        .min_client_api_version
        .is_some_and(|min| min > DESKTOP_API_VERSION)
    {
        return Err(
            "This server needs a newer RushDino Desktop. Update the app, then connect again."
                .to_owned(),
        );
    }
    if uses_device_key && health.api_version.unwrap_or(1) < 2 {
        return Err("This server runs an older RushDino that does not know device keys. Update RushDino on the server (rushdino update), then connect again.".to_owned());
    }
    Ok(())
}

impl Drop for BackendProcess {
    fn drop(&mut self) {
        self.stop();
    }
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Guards against matching the desktop app's own executable on case-insensitive APFS
/// (e.g., `RushDino` vs `rushdino`).
pub(crate) fn is_same_executable(candidate: &Path, own_exe: Option<&Path>) -> bool {
    let Some(own) = own_exe else {
        return false;
    };

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(a), Ok(b)) = (std::fs::metadata(candidate), std::fs::metadata(own))
            && a.dev() == b.dev()
            && a.ino() == b.ino()
        {
            return true;
        }
    }

    let cand_canon = std::fs::canonicalize(candidate).unwrap_or_else(|_| candidate.to_path_buf());
    let own_canon = std::fs::canonicalize(own).unwrap_or_else(|_| own.to_path_buf());

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        cand_canon.to_string_lossy().to_lowercase() == own_canon.to_string_lossy().to_lowercase()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        cand_canon == own_canon
    }
}

fn spawn_stderr_collector(mut stderr: std::process::ChildStderr, buf: Arc<Mutex<String>>) {
    std::thread::Builder::new()
        .name("rushdino-stderr".to_owned())
        .spawn(move || {
            let mut chunk = [0u8; 1024];
            let mut raw = Vec::new();
            while let Ok(n) = stderr.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&chunk[..n]);
                if raw.len() > MAX_STDERR_BYTES {
                    let drop_n = raw.len() - MAX_STDERR_BYTES;
                    raw.drain(..drop_n);
                }
                if let Ok(mut guard) = buf.lock() {
                    *guard = String::from_utf8_lossy(&raw).trim().to_owned();
                }
            }
        })
        .ok();
}

fn read_stderr_tail(buf: Option<&Arc<Mutex<String>>>) -> String {
    buf.and_then(|b| b.lock().ok())
        .map(|g| g.clone())
        .unwrap_or_default()
}
