#[cfg(any(not(target_os = "macos"), test))]
use std::io::Read as _;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
#[cfg(any(not(target_os = "macos"), test))]
use std::process::{Child, Command, Stdio};
#[cfg(any(not(target_os = "macos"), test))]
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

#[cfg(any(not(target_os = "macos"), test))]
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
#[cfg(any(not(target_os = "macos"), test))]
use crate::client::signer::Signer;
use crate::models::HealthResponse;

/// The API generation this desktop speaks: 2 signs remote requests with its own device key; 3
/// signs the query string too and pins a server's own certificate.
pub const DESKTOP_API_VERSION: u32 = 3;
/// The level of server data this desktop reads: the highest level in `api-contract.txt`. A
/// server below it lacks some of the routes and fields the app shows, so the app shows none of
/// its data until it updates. The repo rules keep it equal to the server's `API_LEVEL`.
pub const DESKTOP_API_LEVEL: u32 = 12;

#[cfg(any(not(target_os = "macos"), test))]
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
#[cfg(any(not(target_os = "macos"), test))]
const PARENT_LIFELINE_ENV: &str = "RUSHDINO_PARENT_LIFELINE";

/// Connects to a user service or remote server, or supervises an app-bound fallback process.
#[derive(Debug)]
pub struct BackendProcess {
    pub base_url: String,
    pub credential: Credential,
    #[cfg(any(not(target_os = "macos"), test))]
    child: Option<Child>,
}

impl BackendProcess {
    /// Discover an existing CLI data directory without opening any files inside it.
    pub fn local_data_folder() -> Option<PathBuf> {
        local_home().filter(|home| home.is_dir())
    }

    /// Probe the configured local server without reading credentials or starting a service.
    #[cfg(any(target_os = "macos", test))]
    pub async fn discover_local() -> Option<String> {
        let home = local_home()?;
        let hint = std::env::var("RUSHDINO_URL").ok();
        Self::discover_local_at(&home, hint.as_deref()).await
    }

    #[cfg(any(target_os = "macos", test))]
    async fn discover_local_at(home: &Path, hint: Option<&str>) -> Option<String> {
        let mut candidates = Vec::new();
        if let Some(url) = hint.and_then(normalize_local_hint) {
            candidates.push(url);
        }
        if let Ok(url) = local_base_url(home)
            && !candidates.contains(&url)
        {
            candidates.push(url);
        }
        for base_url in candidates {
            if let Ok(health) = local_health(&base_url).await
                && health.status == "ok"
                && health.service.as_deref() == Some("rushdino")
            {
                return Some(base_url);
            }
        }
        None
    }

    /// Stable identity of the configured data home, containing no credential.
    #[cfg(any(target_os = "macos", test))]
    pub fn local_identity() -> Result<String> {
        let home = local_home().context("Could not locate the local RushDino home")?;
        local_identity_for(&home)
    }

    /// Called only after the user approves connecting to the local installation.
    #[cfg(any(target_os = "macos", test))]
    pub async fn connect_existing_local(
        expected_url: &str,
        expected_home_id: &str,
    ) -> Result<(Self, HealthResponse)> {
        let home = local_home().context("Could not locate the local RushDino home")?;
        if local_identity_for(&home)? != expected_home_id {
            bail!("The local RushDino data directory changed. Approve it again before connecting.");
        }
        let hint = std::env::var("RUSHDINO_URL").ok();
        let secret = hint
            .as_deref()
            .and_then(normalize_local_hint)
            .filter(|url| url == expected_url)
            .and_then(|_| std::env::var("RUSH_DINO_API_SECRET").ok());
        Self::connect_existing_local_at(
            &home,
            expected_url,
            expected_home_id,
            hint.as_deref(),
            secret.as_deref(),
        )
        .await
    }

    #[cfg(any(target_os = "macos", test))]
    async fn connect_existing_local_at(
        home: &Path,
        expected_url: &str,
        expected_home_id: &str,
        hint: Option<&str>,
        supplied_secret: Option<&str>,
    ) -> Result<(Self, HealthResponse)> {
        if local_identity_for(home)? != expected_home_id {
            bail!("The local RushDino data directory changed. Approve it again before connecting.");
        }
        let hinted_url = hint.and_then(normalize_local_hint);
        let use_hint = hinted_url.as_deref() == Some(expected_url);
        let base_url = if use_hint {
            expected_url.to_owned()
        } else {
            local_base_url(home)?
        };
        if base_url != expected_url {
            bail!("The configured local endpoint changed. Discover it again before connecting.");
        }
        let health = local_health(&base_url).await?;
        if health.status != "ok" || health.service.as_deref() != Some("rushdino") {
            bail!("The configured local endpoint is not a RushDino server.");
        }
        check_server_compat(&health, false).map_err(anyhow::Error::msg)?;
        if local_identity_for(home)? != expected_home_id {
            bail!("The local RushDino data directory changed. Approve it again before connecting.");
        }
        let override_secret = supplied_secret.filter(|s| use_hint && !s.trim().is_empty());
        let secret = if let Some(secret) = override_secret {
            secret.to_owned()
        } else {
            let raw = std::fs::read_to_string(home.join("credentials.toml"))
                .context("Could not read the local RushDino credential")?;
            let credentials: LocalCredentials = toml::from_str(&raw)
                .map_err(|_| anyhow::anyhow!("Could not parse the local RushDino credential"))?;
            credentials
                .api_secret
                .filter(|s| !s.trim().is_empty())
                .context("The local RushDino installation has no operator credential")?
        };
        let secret = secret.trim();
        let secret_hex = if hex::decode(secret).is_ok() {
            secret.to_owned()
        } else {
            hex::encode(secret)
        };
        let credential = Credential::operator_hex(&secret_hex).map_err(anyhow::Error::msg)?;
        let response = local_http_client()?
            .get(format!("{base_url}/api/config"))
            .timeout(Duration::from_secs(5))
            .header(
                reqwest::header::AUTHORIZATION,
                credential.authorization("GET", "/api/config", b""),
            )
            .send()
            .await
            .context("Could not authenticate the local RushDino server")?;
        if !response.status().is_success() {
            bail!(
                "The local RushDino server rejected authentication (HTTP {}).",
                response.status()
            );
        }
        let actual_home = response
            .headers()
            .get("x-rushdino-home-id")
            .and_then(|v| v.to_str().ok());
        if actual_home != Some(expected_home_id) {
            bail!("The local RushDino server uses a different or unverified data directory.");
        }
        Ok((
            Self {
                base_url,
                credential,
                #[cfg(any(not(target_os = "macos"), test))]
                child: None,
            },
            health,
        ))
    }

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
        Self::verify_remote_auth(&base_url, &credential, None).await?;
        // A server's remote port tells an unsigned caller only what connecting needs; the signed
        // answer has the rest (version, provider).
        let health = crate::client::ApiClient::with_credential(&base_url, credential.clone())
            .health()
            .await
            .unwrap_or(health);
        Ok((
            Self {
                base_url,
                credential,
                #[cfg(any(not(target_os = "macos"), test))]
                child: None,
            },
            health,
        ))
    }

    /// Connects to the local user service, falling back to an app-bound child if unavailable.
    #[cfg(any(not(target_os = "macos"), test))]
    pub async fn start() -> Result<(Self, HealthResponse)> {
        let bin = Self::resolve_server_binary()?;
        if let Some(service) = Self::start_user_service(&bin).await? {
            return Ok(service);
        }
        Self::start_app_bound(&bin).await
    }

    /// The CLI serializes service registration and returns the local endpoint and operator
    /// credential over a private pipe. A service that answers but fails authentication is an
    /// error, never a reason to start another server against the same data.
    #[cfg(any(not(target_os = "macos"), test))]
    async fn start_user_service(bin: &Path) -> Result<Option<(Self, HealthResponse)>> {
        let mut command = tokio::process::Command::new(bin);
        command
            .arg("desktop-service")
            .env_remove("RUSHDINO_HOST")
            .env_remove("RUSHDINO_PORT")
            .env_remove("RUSH_DINO_API_SECRET")
            .stdin(Stdio::null())
            .kill_on_drop(true);
        let output = tokio::time::timeout(Duration::from_secs(30), command.output())
            .await
            .context("local service startup timed out; check the service before retrying")?
            .context("failed to start local service helper")?;
        if !output.status.success() {
            bail!(
                "Could not verify local service startup. Close older RushDino servers and update the bundled server, then retry."
            );
        }
        let line = output
            .stdout
            .split(|byte| *byte == b'\n')
            .rev()
            .find(|line| !line.is_empty())
            .context("local service helper returned no connection details")?;
        let reply: ServiceReply = serde_json::from_slice(line)
            .context("local service helper returned invalid connection details")?;
        let details = match reply {
            ServiceReply::Blocked { blocked_reason } => bail!("{blocked_reason}"),
            ServiceReply::Unavailable { unavailable: true } => return Ok(None),
            ServiceReply::Unavailable { unavailable: false } => {
                bail!("Invalid local service status.")
            }
            ServiceReply::Connection(details) => details,
        };
        let credential =
            Credential::operator_hex(&details.secret_hex).map_err(|err| anyhow::anyhow!(err))?;
        let health = Self::wait_until_remote_healthy(&details.base_url).await?;
        check_server_compat(&health, false).map_err(|err| anyhow::anyhow!(err))?;
        Self::verify_remote_auth(&details.base_url, &credential, Some(&details.home_id)).await?;
        Ok(Some((
            Self {
                base_url: details.base_url,
                credential,
                #[cfg(any(not(target_os = "macos"), test))]
                child: None,
            },
            health,
        )))
    }

    #[cfg(any(not(target_os = "macos"), test))]
    pub async fn start_app_bound(bin: &Path) -> Result<(Self, HealthResponse)> {
        let port = Self::free_port()?;
        let base_url = format!("http://127.0.0.1:{port}");
        let secret_hex = Signer::random_secret_hex();

        let mut cmd = Self::server_command(bin, port, &secret_hex);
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
    #[cfg(any(not(target_os = "macos"), test))]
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

    /// This desktop started the server itself (a child it supervises), so app and server are one
    /// install and update together. On macOS the app only connects to a service.
    pub fn is_app_bound(&self) -> bool {
        #[cfg(any(not(target_os = "macos"), test))]
        {
            self.child.is_some()
        }
        #[cfg(not(any(not(target_os = "macos"), test)))]
        {
            false
        }
    }

    /// Gracefully terminates any spawned child process.
    pub fn stop(&mut self) {
        #[cfg(any(not(target_os = "macos"), test))]
        {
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
    }

    async fn wait_until_remote_healthy(base_url: &str) -> Result<HealthResponse> {
        let client = crate::client::tls::client_for(base_url);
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
                    last_err = pairing::format_connection_error(
                        base_url,
                        &crate::client::tls::error_text(&err),
                    );
                    // A changed certificate does not get better by asking again.
                    if crate::client::tls::is_certificate_changed(&crate::client::tls::error_text(
                        &err,
                    )) {
                        break;
                    }
                }
            }
            if attempt < 5 {
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }

        bail!("{last_err}")
    }

    async fn verify_remote_auth(
        base_url: &str,
        credential: &Credential,
        expected_home: Option<&str>,
    ) -> Result<()> {
        let client = crate::client::tls::client_for(base_url);
        let auth = credential.authorization("GET", "/api/config", b"");
        let resp = client
            .get(format!("{base_url}/api/config"))
            .timeout(Duration::from_secs(5))
            .header(reqwest::header::AUTHORIZATION, auth)
            .send()
            .await
            .map_err(|err| {
                anyhow::anyhow!(pairing::format_connection_error(
                    base_url,
                    &crate::client::tls::error_text(&err)
                ))
            })?;

        let status = resp.status();
        if status.is_success() {
            if let Some(expected) = expected_home {
                let actual = resp
                    .headers()
                    .get("x-rushdino-home-id")
                    .and_then(|value| value.to_str().ok());
                if actual != Some(expected) {
                    bail!(
                        "The local service is using a different or unverified data directory. Stop it before connecting this desktop."
                    );
                }
            }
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

    #[cfg(any(not(target_os = "macos"), test))]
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
    /// 5. The usual install folders ([`usual_install_dirs`]), which an app opened from the
    ///    Finder does not have on its `PATH`
    pub fn resolve_server_binary() -> Result<PathBuf> {
        let own_exe = std::env::current_exe().ok();
        let env_override = std::env::var_os("RUSHDINO_SERVER_BIN")
            .map(PathBuf::from)
            .filter(|p| !p.as_os_str().is_empty());
        let path_env = std::env::var_os("PATH");
        let install_dirs = usual_install_dirs(dirs::home_dir().as_deref());
        Self::resolve_server_binary_from(
            env_override,
            own_exe.as_deref(),
            path_env.as_deref(),
            &install_dirs,
        )
    }

    pub fn resolve_server_binary_from(
        env_override: Option<PathBuf>,
        own_exe: Option<&Path>,
        path_env: Option<&std::ffi::OsStr>,
        install_dirs: &[PathBuf],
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
        for dir in install_dirs {
            candidates.push(dir.join(SERVER_BINARY_NAME));
        }

        for candidate in candidates {
            if is_executable_file(&candidate) && !is_same_executable(&candidate, own_exe) {
                return Ok(candidate);
            }
        }

        bail!("rushdino binary not found (set RUSHDINO_SERVER_BIN)")
    }
}

#[cfg(any(target_os = "macos", test))]
#[derive(serde::Deserialize)]
struct LocalConfig {
    #[serde(default = "default_local_host")]
    host: String,
    #[serde(default = "default_local_port")]
    port: u16,
}

#[cfg(any(target_os = "macos", test))]
#[derive(serde::Deserialize)]
struct LocalCredentials {
    api_secret: Option<String>,
}

#[cfg(any(target_os = "macos", test))]
fn default_local_host() -> String {
    "127.0.0.1".to_owned()
}
#[cfg(any(target_os = "macos", test))]
fn default_local_port() -> u16 {
    28847
}

pub(super) fn local_home() -> Option<PathBuf> {
    std::env::var_os("RUSHDINO_HOME")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|home| home.join(".rushdino")))
}

#[cfg(any(target_os = "macos", test))]
fn local_identity_for(home: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    let canonical = home
        .canonicalize()
        .context("Could not verify the local RushDino home")?;
    Ok(hex::encode(Sha256::digest(
        canonical.as_os_str().as_encoded_bytes(),
    )))
}

#[cfg(any(target_os = "macos", test))]
fn local_base_url(home: &Path) -> Result<String> {
    let contents = match std::fs::read_to_string(home.join("config.toml")) {
        Ok(contents) => contents,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(err.into()),
    };
    let config: LocalConfig =
        toml::from_str(&contents).context("Could not parse local server configuration")?;
    let host = match config.host.as_str() {
        "127.0.0.1" | "localhost" | "0.0.0.0" => "127.0.0.1",
        "::" | "::1" | "[::1]" | "[::]" => "[::1]",
        _ => bail!("The configured local server is not reachable over loopback."),
    };
    if config.port == 0 {
        bail!("The local server port is invalid.");
    }
    Ok(format!("http://{host}:{}", config.port))
}

#[cfg(any(target_os = "macos", test))]
fn normalize_local_hint(hint: &str) -> Option<String> {
    let url = reqwest::Url::parse(hint.trim()).ok()?;
    if url.scheme() != "http"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let host = match url.host_str()? {
        "localhost" | "127.0.0.1" => "127.0.0.1",
        "::1" | "[::1]" => "[::1]",
        _ => return None,
    };
    let port = url.port_or_known_default()?;
    if port == 0 {
        return None;
    }
    Some(format!("http://{host}:{port}"))
}

#[cfg(any(target_os = "macos", test))]
fn local_http_client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()?)
}

#[cfg(any(target_os = "macos", test))]
async fn local_health(base_url: &str) -> Result<HealthResponse> {
    let response = local_http_client()?
        .get(format!("{base_url}/healthz"))
        .timeout(LOCAL_HEALTH_TIMEOUT)
        .send()
        .await?;
    if !response.status().is_success() {
        bail!("Local RushDino health check failed.");
    }
    Ok(response.json().await?)
}

#[cfg(any(not(target_os = "macos"), test))]
#[derive(serde::Deserialize)]
struct ServiceConnection {
    base_url: String,
    secret_hex: String,
    home_id: String,
}

#[cfg(any(not(target_os = "macos"), test))]
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum ServiceReply {
    Blocked { blocked_reason: String },
    Unavailable { unavailable: bool },
    Connection(ServiceConnection),
}

/// Why this desktop and a server cannot talk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompatIssue {
    /// The server needs a newer desktop: update the app.
    ServerNeedsNewerApp,
    /// The server is older than this desktop can use: update the server.
    ServerTooOld,
}

const MSG_NEEDS_NEWER_APP: &str =
    "This server needs a newer RushDino Desktop. Update the app, then connect again.";
const MSG_NO_DEVICE_KEYS: &str = "This server runs an older RushDino that does not know device keys. Update RushDino on the server (rushdino upgrade), then connect again.";
const MSG_SERVER_OLDER: &str = "This server runs an older RushDino. Update RushDino on the server (rushdino upgrade), then connect again.";

impl CompatIssue {
    /// The message the connection error page shows.
    pub fn message(self, device_keys: bool) -> &'static str {
        match (self, device_keys) {
            (Self::ServerNeedsNewerApp, _) => MSG_NEEDS_NEWER_APP,
            (Self::ServerTooOld, true) => MSG_NO_DEVICE_KEYS,
            (Self::ServerTooOld, false) => MSG_SERVER_OLDER,
        }
    }

    /// Recognises a message [`check_server_compat`] produced (a connection error carries only
    /// the text).
    pub fn from_message(message: &str) -> Option<Self> {
        let message = message.trim();
        if message == MSG_NEEDS_NEWER_APP {
            Some(Self::ServerNeedsNewerApp)
        } else if message == MSG_NO_DEVICE_KEYS || message == MSG_SERVER_OLDER {
            Some(Self::ServerTooOld)
        } else {
            None
        }
    }
}

/// What keeps this desktop and the server from talking, if anything.
pub fn server_compat_issue(
    health: &HealthResponse,
    uses_device_key: bool,
) -> Option<(CompatIssue, bool)> {
    if health
        .min_client_api_version
        .is_some_and(|min| min > DESKTOP_API_VERSION)
    {
        return Some((CompatIssue::ServerNeedsNewerApp, false));
    }
    if uses_device_key && health.api_version.unwrap_or(1) < 2 {
        return Some((CompatIssue::ServerTooOld, true));
    }
    // Before 3 the server signs requests without their query string.
    if health.api_version.unwrap_or(1) < DESKTOP_API_VERSION {
        return Some((CompatIssue::ServerTooOld, false));
    }
    None
}

/// The server offers less than this desktop reads: some of its data would be missing.
pub fn server_behind_app(health: &HealthResponse) -> bool {
    health.api_level.unwrap_or(0) < DESKTOP_API_LEVEL
}

/// Refuses a server that needs a newer desktop, and a server from before device keys when this
/// desktop signs with one.
pub fn check_server_compat(health: &HealthResponse, uses_device_key: bool) -> Result<(), String> {
    match server_compat_issue(health, uses_device_key) {
        Some((issue, device_keys)) => Err(issue.message(device_keys).to_owned()),
        None => Ok(()),
    }
}

impl Drop for BackendProcess {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Where `install.sh` and Homebrew put `rushdino` on macOS and Linux. An app opened from the
/// Finder or the Dock gets launchd's short `PATH` (`/usr/bin:/bin:/usr/sbin:/sbin`), which has
/// none of them, so the desktop looks here after `PATH`.
pub fn usual_install_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    if cfg!(windows) {
        return Vec::new();
    }
    let mut dirs: Vec<PathBuf> = home
        .map(|home| home.join(".local/bin"))
        .into_iter()
        .collect();
    dirs.push(PathBuf::from("/opt/homebrew/bin"));
    dirs.push(PathBuf::from("/usr/local/bin"));
    dirs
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

#[cfg(any(not(target_os = "macos"), test))]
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

#[cfg(any(not(target_os = "macos"), test))]
fn read_stderr_tail(buf: Option<&Arc<Mutex<String>>>) -> String {
    buf.and_then(|b| b.lock().ok())
        .map(|g| g.clone())
        .unwrap_or_default()
}

#[cfg(all(test, unix))]
mod service_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn approved_local_connection_requires_signature_and_matching_home() {
        use sha2::{Digest, Sha256};
        for (matching_home, use_hint, env_credential) in [
            (true, false, false),
            (false, false, false),
            (true, true, true),
            (true, true, false),
        ] {
            let home = tempfile::tempdir().unwrap();
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            std::fs::write(
                home.path().join("config.toml"),
                format!("port = {}\n", addr.port()),
            )
            .unwrap();
            std::fs::write(
                home.path().join("credentials.toml"),
                "api_secret = '00112233'\n",
            )
            .unwrap();
            if env_credential {
                std::fs::remove_file(home.path().join("credentials.toml")).unwrap();
            }
            if use_hint {
                std::fs::write(home.path().join("config.toml"), "port = 1\n").unwrap();
            }
            let home_id = hex::encode(Sha256::digest(
                home.path()
                    .canonicalize()
                    .unwrap()
                    .as_os_str()
                    .as_encoded_bytes(),
            ));
            let expected_home_id = home_id.clone();
            let server = tokio::spawn(async move {
                for index in 0..3 {
                    let (mut stream, _) = listener.accept().await.unwrap();
                    let mut buffer = [0; 8192];
                    let n = stream.read(&mut buffer).await.unwrap();
                    let request = String::from_utf8_lossy(&buffer[..n]);
                    let header = if index == 2 {
                        let authorization = request
                            .lines()
                            .find_map(|line| line.strip_prefix("authorization: "))
                            .unwrap();
                        let values: Vec<_> = authorization
                            .strip_prefix("HMAC-SHA256 ")
                            .unwrap()
                            .split('.')
                            .collect();
                        assert_eq!(values.len(), 3);
                        assert_eq!(
                            authorization,
                            Signer::authorization_with_params(
                                &[0, 17, 34, 51],
                                "GET",
                                "/api/config",
                                b"",
                                values[0].parse().unwrap(),
                                values[1]
                            )
                        );
                        format!(
                            "x-rushdino-home-id: {}\r\n",
                            if matching_home { &home_id } else { "wrong" }
                        )
                    } else {
                        assert!(!request.to_ascii_lowercase().contains("authorization:"));
                        String::new()
                    };
                    let body = if index == 2 {
                        "{}"
                    } else {
                        r#"{"status":"ok","service":"rushdino","api_version":3}"#
                    };
                    let response = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n{header}content-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    stream.write_all(response.as_bytes()).await.unwrap();
                }
            });
            let expected = format!("http://{addr}");
            assert!(
                BackendProcess::connect_existing_local_at(
                    home.path(),
                    &expected,
                    "wrong",
                    None,
                    None
                )
                .await
                .is_err()
            );
            let hint = use_hint.then(|| format!("http://localhost:{}", addr.port()));
            assert_eq!(
                BackendProcess::discover_local_at(home.path(), hint.as_deref()).await,
                Some(expected.clone())
            );
            assert!(
                BackendProcess::connect_existing_local_at(
                    home.path(),
                    "http://127.0.0.1:1",
                    &expected_home_id,
                    None,
                    None
                )
                .await
                .is_err()
            );
            let connected = BackendProcess::connect_existing_local_at(
                home.path(),
                &expected,
                &expected_home_id,
                hint.as_deref(),
                env_credential.then_some("00112233"),
            )
            .await;
            assert_eq!(connected.is_ok(), matching_home);
            server.await.unwrap();
        }
    }

    #[test]
    fn local_override_requires_a_plain_loopback_origin() {
        assert_eq!(
            normalize_local_hint("http://localhost:1234/"),
            Some("http://127.0.0.1:1234".into())
        );
        for hint in [
            "http://example.com:1234",
            "https://localhost:1234",
            "http://user@localhost:1234",
            "http://localhost:1234/path",
            "http://localhost:1234/?secret=1",
            "http://localhost:1234/#fragment",
        ] {
            assert!(normalize_local_hint(hint).is_none(), "{hint}");
        }
    }

    #[tokio::test]
    async fn local_discovery_does_not_follow_redirects() {
        let home = tempfile::tempdir().unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        std::fs::write(
            home.path().join("config.toml"),
            format!("port = {}\n", addr.port()),
        )
        .unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buffer = [0; 1024];
            let _ = stream.read(&mut buffer).await.unwrap();
            stream.write_all(b"HTTP/1.1 302 Found\r\nlocation: http://example.com/\r\ncontent-length: 0\r\n\r\n").await.unwrap();
        });
        assert!(
            BackendProcess::discover_local_at(home.path(), None)
                .await
                .is_none()
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn unavailable_service_requests_app_bound_fallback() {
        let dir =
            std::env::temp_dir().join(format!("rushdino-service-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let bin = dir.join("rushdino");
        std::fs::write(&bin, "#!/bin/sh\nprintf '%s\\n' '{\"unavailable\":true}'\n").unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(
            BackendProcess::start_user_service(&bin)
                .await
                .unwrap()
                .is_none()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn ambiguous_service_never_requests_fallback() {
        let dir =
            std::env::temp_dir().join(format!("rushdino-service-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let bin = dir.join("rushdino");
        std::fs::write(
            &bin,
            "#!/bin/sh\nprintf '%s\\n' '{\"blocked_reason\":\"Close older servers\"}'\n",
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o700)).unwrap();
        let error = BackendProcess::start_user_service(&bin).await.unwrap_err();
        assert!(error.to_string().contains("Close older servers"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn local_service_requires_authenticated_matching_home() {
        for (actual_home, accepted) in [("same", true), ("other", false)] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                for index in 0..2 {
                    let (mut stream, _) = listener.accept().await.unwrap();
                    let mut request = [0; 8192];
                    let n = stream.read(&mut request).await.unwrap();
                    let request = String::from_utf8_lossy(&request[..n]);
                    let (body, header) = if index == 0 {
                        (r#"{"status":"ok","api_version":3}"#, String::new())
                    } else {
                        assert!(request.to_ascii_lowercase().contains("authorization:"));
                        ("{}", format!("x-rushdino-home-id: {actual_home}\r\n"))
                    };
                    let response = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n{header}content-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    stream.write_all(response.as_bytes()).await.unwrap();
                }
            });
            let dir = std::env::temp_dir()
                .join(format!("rushdino-service-test-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir(&dir).unwrap();
            let bin = dir.join("rushdino");
            let details = serde_json::json!({ "base_url": format!("http://{addr}"), "secret_hex": "00", "home_id": "same" });
            std::fs::write(&bin, format!("#!/bin/sh\nprintf '%s\\n' '{}'\n", details)).unwrap();
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o700)).unwrap();
            let result = BackendProcess::start_user_service(&bin).await;
            assert_eq!(result.is_ok(), accepted);
            if let Ok(Some((mut process, _))) = result {
                process.stop();
            }
            server.await.unwrap();
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}
