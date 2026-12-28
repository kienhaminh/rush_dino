// crates/cli/src/api_client.rs
use std::{
    collections::BTreeMap,
    fmt, fs,
    io::Read,
    path::{Path, PathBuf},
    sync::RwLock,
    time::Duration,
};

use rand::Rng;
use reqwest::{Client, Method};
use rushdino_common::{AppConfig, AppError, CredentialsConfig, Result};
use rushdino_security::{
    auth_hmac::{canonical_message, compute_hmac, request_target},
    device_auth::{device_authorization_from_seed, is_device_id},
};
use serde::Deserialize;
use serde_json::Value;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_KEY_FILE_BYTES: u64 = 1024 * 1024;
const SERVERS_PATH_ENV: &str = "RUSHDINO_DESKTOP_SERVERS_PATH";
const SERVER_TARGET_ENV: &str = "RUSHDINO_SERVER";
const SERVER_URL_ENV: &str = "RUSHDINO_URL";
const DEVICE_KEY_ENV: &str = "RUSHDINO_DEVICE_KEY";
const API_SECRET_ENV: &str = rushdino_common::config::API_SECRET_ENV;
const STORED_DEVICE_PREFIX: &str = "ed25519:";
const DEVICE_KEYS_FILE_NAME: &str = "device-keys.json";
#[cfg(not(target_os = "macos"))]
const DEBUG_KEYS_FILE_NAME: &str = "dev-device-keys.json";

static CLI_SERVER_OVERRIDE: RwLock<Option<String>> = RwLock::new(None);

/// Sets the global `--server <TARGET>` override for this CLI process.
pub fn set_cli_server_override(target: Option<String>) -> Result<()> {
    let cleaned = match target {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err(AppError::Validation(
                    "--server value cannot be empty".into(),
                ));
            }
            Some(trimmed.to_owned())
        }
        None => None,
    };
    *CLI_SERVER_OVERRIDE
        .write()
        .unwrap_or_else(|e| e.into_inner()) = cleaned;
    Ok(())
}

pub(crate) fn active_server_target() -> Option<String> {
    if let Some(target) = CLI_SERVER_OVERRIDE
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    {
        return Some(target);
    }
    for var in [SERVER_TARGET_ENV, SERVER_URL_ENV] {
        if let Ok(val) = std::env::var(var) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

#[derive(Clone)]
enum AuthMethod {
    None,
    Hmac(Vec<u8>),
    DeviceEd25519 { device_id: String, seed: [u8; 32] },
}

impl fmt::Debug for AuthMethod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None => f.write_str("AuthMethod::None"),
            Self::Hmac(_) => f.write_str("AuthMethod::Hmac(..)"),
            Self::DeviceEd25519 { device_id, .. } => f
                .debug_struct("AuthMethod::DeviceEd25519")
                .field("device_id", device_id)
                .finish_non_exhaustive(),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedServers {
    active_profile_id: Option<String>,
    #[serde(default)]
    profiles: Vec<SavedServerProfile>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedServerProfile {
    id: String,
    name: String,
    kind: String,
    api_url: Option<String>,
    cert_sha256: Option<String>,
}

#[derive(Debug)]
pub struct ApiClient {
    client: Client,
    base_url: String,
    auth: AuthMethod,
}

impl ApiClient {
    fn build_http_client(no_proxy: bool) -> Result<Client> {
        let mut builder = Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none());
        if no_proxy {
            builder = builder.no_proxy();
        }
        builder
            .build()
            .map_err(|_| AppError::Agent("Cannot initialize HTTP client".into()))
    }

    pub(crate) fn base_url_for(config: &AppConfig) -> String {
        // The API port is plain HTTP on this computer; other computers use the remote port.
        let host = match config.host.as_str() {
            "0.0.0.0" => "127.0.0.1",
            "::" => "::1",
            host => host,
        };
        let host = match host.parse::<std::net::IpAddr>() {
            Ok(std::net::IpAddr::V6(ip)) => format!("[{ip}]"),
            _ => host.to_owned(),
        };
        format!("http://{host}:{}", config.port)
    }

    pub(crate) fn unsigned(config: &AppConfig) -> Result<Self> {
        Ok(Self {
            client: Self::build_http_client(true)?,
            base_url: Self::base_url_for(config),
            auth: AuthMethod::None,
        })
    }

    /// Builds an unsigned client for `/healthz` respecting `--server` / `RUSHDINO_SERVER` / `RUSHDINO_URL`.
    pub fn unsigned_for_target() -> Result<Self> {
        if let Some(target) = active_server_target() {
            let resolved = resolve_target_endpoint(
                &target,
                &servers_file_path(),
                std::env::var(DEVICE_KEY_ENV).ok().as_deref(),
                std::env::var(API_SECRET_ENV).ok().as_deref(),
                false,
            )?;
            return match resolved {
                ResolvedTarget::Local { url_override } => {
                    let base_url = match url_override {
                        Some(url) => url,
                        None => Self::base_url_for(&AppConfig::load()?),
                    };
                    Ok(Self {
                        client: Self::build_http_client(true)?,
                        base_url,
                        auth: AuthMethod::None,
                    })
                }
                ResolvedTarget::Remote { base_url, .. } => Ok(Self {
                    client: Self::build_http_client(is_loopback_url(&base_url))?,
                    base_url,
                    auth: AuthMethod::None,
                }),
            };
        }
        Self::unsigned(&AppConfig::load()?)
    }

    pub fn try_new() -> Result<Self> {
        if let Some(target) = active_server_target() {
            let resolved = resolve_target_endpoint(
                &target,
                &servers_file_path(),
                std::env::var(DEVICE_KEY_ENV).ok().as_deref(),
                std::env::var(API_SECRET_ENV).ok().as_deref(),
                true,
            )?;
            return match resolved {
                ResolvedTarget::Local { url_override } => {
                    let mut client = Self::try_local()?;
                    if let Some(url) = url_override {
                        client.base_url = url;
                    }
                    Ok(client)
                }
                ResolvedTarget::Remote { base_url, auth } => Ok(Self {
                    client: Self::build_http_client(is_loopback_url(&base_url))?,
                    base_url,
                    auth,
                }),
            };
        }
        Self::try_local()
    }

    fn try_local() -> Result<Self> {
        let config = AppConfig::load()?;
        // The operator always signs. A home that predates the secret gets one here; the
        // server writes the same file on its first start.
        let credential_error = |error| {
            AppError::Validation(format!(
                "cannot read the operator's credentials to sign this request ({error})"
            ))
        };
        let credentials = CredentialsConfig::load().map_err(credential_error)?;
        let secret = match credentials.api_secret() {
            Some(secret) => secret.to_owned(),
            None => CredentialsConfig::ensure_api_secret_at(
                &rushdino_common::init::default_home_dir().join("credentials.toml"),
            )
            .map_err(credential_error)?,
        };
        let signing_secret = hex::decode(&secret).unwrap_or_else(|_| secret.into_bytes());
        Ok(Self {
            auth: AuthMethod::Hmac(signing_secret),
            ..Self::unsigned(&config)?
        })
    }

    #[cfg(test)]
    pub(crate) fn for_url_for_tests(base_url: String) -> Self {
        Self {
            client: Self::build_http_client(true).expect("test client"),
            base_url,
            auth: AuthMethod::None,
        }
    }

    pub async fn get(&self, path: &str) -> Result<Value> {
        self.request(Method::GET, path, None, None).await
    }

    pub async fn get_with_timeout(&self, path: &str, timeout: Duration) -> Result<Value> {
        self.request(Method::GET, path, None, Some(timeout)).await
    }

    pub async fn post(&self, path: &str, body: Value) -> Result<Value> {
        self.request(Method::POST, path, Some(body), None).await
    }

    pub async fn post_with_timeout(
        &self,
        path: &str,
        body: Value,
        timeout: Duration,
    ) -> Result<Value> {
        self.request(Method::POST, path, Some(body), Some(timeout))
            .await
    }

    pub async fn patch(&self, path: &str, body: Value) -> Result<Value> {
        self.request(Method::PATCH, path, Some(body), None).await
    }

    pub async fn delete(&self, path: &str) -> Result<Value> {
        self.request(Method::DELETE, path, None, None).await
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        timeout: Option<Duration>,
    ) -> Result<Value> {
        let bytes = body
            .as_ref()
            .map(serde_json::to_vec)
            .transpose()
            .map_err(|_| AppError::Validation("Cannot serialize request".into()))?;
        self.request_raw(method, path, bytes, timeout).await
    }

    async fn request_raw(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
        timeout: Option<Duration>,
    ) -> Result<Value> {
        let response = self
            .signed(method, path, body, timeout)
            .send()
            .await
            .map_err(|e| AppError::Agent(format!("Request failed: {e}")))?;
        self.parse_response(response).await
    }

    /// Opens a GET whose body the caller reads as it arrives, allowing `timeout` for all of
    /// it; a failure status is an error with the server's message.
    pub async fn download(&self, path: &str, timeout: Duration) -> Result<reqwest::Response> {
        let response = self
            .signed(Method::GET, path, None, Some(timeout))
            .send()
            .await
            .map_err(|e| AppError::Agent(format!("Request failed: {e}")))?;
        if response.status().is_success() {
            return Ok(response);
        }
        Err(self
            .parse_response(response)
            .await
            .err()
            .unwrap_or_else(|| AppError::Agent("Server refused the download".into())))
    }

    /// Sends `body` without failing on non-2xx HTTP status; returns `(status, text)`.
    pub async fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
    ) -> Result<(u16, String)> {
        let response = self
            .signed(method, path, body, None)
            .send()
            .await
            .map_err(|e| AppError::Agent(format!("Request failed: {e}")))?;
        let status = response.status().as_u16();
        let text = response
            .text()
            .await
            .map_err(|e| AppError::Agent(format!("Response lost: {e}")))?;
        Ok((status, text))
    }

    fn signed(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
        timeout: Option<Duration>,
    ) -> reqwest::RequestBuilder {
        let url = format!("{}{}", self.base_url, path);
        let bytes = body.as_deref().unwrap_or_default();
        let mut request = self.client.request(method.clone(), &url);
        if let Some(timeout) = timeout {
            request = request.timeout(timeout);
        }
        if !matches!(self.auth, AuthMethod::None) {
            let now = rushdino_common::time::unix_secs();
            let nonce = format!("{:032x}", rand::rng().random::<u128>());
            // The path and query string as sent (API version 3).
            let target = reqwest::Url::parse(&url)
                .map(|url| request_target(&url))
                .unwrap_or_else(|_| path.to_owned());
            let header = match &self.auth {
                AuthMethod::Hmac(secret) => {
                    let signature = compute_hmac(
                        secret,
                        &canonical_message(now, &nonce, method.as_str(), &target, bytes),
                    );
                    format!("HMAC-SHA256 {now}.{nonce}.{signature}")
                }
                AuthMethod::DeviceEd25519 { device_id, seed } => device_authorization_from_seed(
                    seed,
                    device_id,
                    method.as_str(),
                    &target,
                    bytes,
                    now,
                    &nonce,
                ),
                AuthMethod::None => unreachable!(),
            };
            request = request.header(reqwest::header::AUTHORIZATION, header);
        }
        if let Some(body) = body {
            request = request
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body);
        }
        request
    }

    async fn parse_response(&self, res: reqwest::Response) -> Result<Value> {
        if res.status().is_success() {
            if res.status() == reqwest::StatusCode::NO_CONTENT || res.content_length() == Some(0) {
                return Ok(Value::Null);
            }
            res.json::<Value>()
                .await
                .map_err(|e| AppError::Agent(format!("Failed to parse response: {e}")))
        } else {
            let status = res.status();
            let body = res.text().await.unwrap_or_default();
            if let Some(env) = parse_api_error_envelope(&body) {
                if let Some(code) = env.code {
                    return Err(AppError::Agent(format!(
                        "Server error {status} [{code}, retryable={}]: {}",
                        env.retryable, env.error
                    )));
                }
            }
            Err(AppError::Agent(format!("Server error {status}: {body}")))
        }
    }
}

enum ResolvedTarget {
    Local { url_override: Option<String> },
    Remote { base_url: String, auth: AuthMethod },
}

fn servers_file_path() -> PathBuf {
    if let Ok(path) = std::env::var(SERVERS_PATH_ENV) {
        let trimmed = path.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("rushdino-desktop")
        .join("servers.json")
}

fn load_saved_servers(path: &Path) -> Result<SavedServers> {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(SavedServers::default());
        }
        Err(err) => {
            return Err(AppError::Validation(format!(
                "failed to read {}: {err}",
                path.display()
            )));
        }
    };
    serde_json::from_str(&raw)
        .map_err(|err| AppError::Validation(format!("{} is not valid JSON: {err}", path.display())))
}

fn read_json_map_nofollow(path: &Path) -> Result<Option<BTreeMap<String, String>>> {
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = match opts.open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(AppError::Validation(format!(
                "failed to open {}: {err}",
                path.display()
            )));
        }
    };
    let meta = file.metadata().map_err(|err| {
        AppError::Validation(format!("failed to inspect {}: {err}", path.display()))
    })?;
    if !meta.is_file() {
        return Err(AppError::Validation(format!(
            "{} is not a regular file",
            path.display()
        )));
    }
    if meta.len() > MAX_KEY_FILE_BYTES {
        return Err(AppError::Validation(format!(
            "{} exceeds the 1 MiB size limit",
            path.display()
        )));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_KEY_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| AppError::Validation(format!("failed to read {}: {err}", path.display())))?;
    if bytes.len() as u64 > MAX_KEY_FILE_BYTES {
        return Err(AppError::Validation(format!(
            "{} exceeds the 1 MiB size limit",
            path.display()
        )));
    }
    let map = serde_json::from_slice(&bytes).map_err(|err| {
        AppError::Validation(format!("{} is not valid JSON: {err}", path.display()))
    })?;
    Ok(Some(map))
}

fn load_desktop_profile_credential(
    servers_path: &Path,
    profile_id: &str,
) -> Result<Option<String>> {
    #[cfg(target_os = "macos")]
    let candidates = [DEVICE_KEYS_FILE_NAME];
    #[cfg(not(target_os = "macos"))]
    let candidates = [DEVICE_KEYS_FILE_NAME, DEBUG_KEYS_FILE_NAME];

    for file_name in candidates {
        let key_path = servers_path.with_file_name(file_name);
        if let Some(map) = read_json_map_nofollow(&key_path)? {
            if let Some(val) = map.get(profile_id) {
                if !val.trim().is_empty() {
                    return Ok(Some(val.clone()));
                }
            }
        }
    }
    Ok(None)
}

fn parse_device_key_only(raw: &str) -> Result<AuthMethod> {
    let text = raw.trim();
    let Some(rest) = text.strip_prefix(STORED_DEVICE_PREFIX) else {
        return Err(AppError::Validation(format!(
            "{DEVICE_KEY_ENV} must use format ed25519:<device_id>:<64-hex-seed>"
        )));
    };
    let (device_id, seed_hex) = rest.split_once(':').ok_or_else(|| {
        AppError::Validation(
            "invalid device key format; expected ed25519:<device_id>:<64-hex-seed>".into(),
        )
    })?;
    if !is_device_id(device_id) {
        return Err(AppError::Validation(
            "invalid device_id in Ed25519 device key".into(),
        ));
    }
    let seed_bytes = hex::decode(seed_hex)
        .map_err(|_| AppError::Validation("invalid hex seed in Ed25519 device key".into()))?;
    let seed: [u8; 32] = seed_bytes.try_into().map_err(|_| {
        AppError::Validation(
            "Ed25519 device key seed must be exactly 32 bytes (64 hex chars)".into(),
        )
    })?;
    Ok(AuthMethod::DeviceEd25519 {
        device_id: device_id.to_owned(),
        seed,
    })
}

fn parse_stored_credential(raw: &str) -> Result<AuthMethod> {
    let text = raw.trim();
    if text.is_empty() {
        return Err(AppError::Validation("credential is empty".into()));
    }
    if text.starts_with(STORED_DEVICE_PREFIX) {
        return parse_device_key_only(text);
    }
    let decoded = hex::decode(text).map_err(|_| {
        AppError::Validation("stored credential must be valid hex or ed25519:<id>:<seed>".into())
    })?;
    if decoded.is_empty() {
        return Err(AppError::Validation("API secret cannot be empty".into()));
    }
    Ok(AuthMethod::Hmac(decoded))
}

fn parse_env_api_secret(raw: &str) -> Result<AuthMethod> {
    let text = raw.trim();
    if text.is_empty() {
        return Err(AppError::Validation(
            "RUSH_DINO_API_SECRET cannot be empty".into(),
        ));
    }
    let bytes = hex::decode(text).unwrap_or_else(|_| text.as_bytes().to_vec());
    Ok(AuthMethod::Hmac(bytes))
}

fn is_loopback_host(host: &str) -> bool {
    let lower = host.trim_matches(['[', ']']).to_ascii_lowercase();
    lower == "localhost"
        || lower
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn is_loopback_url(url: &str) -> bool {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(is_loopback_host))
        .unwrap_or(false)
}

fn is_plain_loopback_http(url: &str) -> bool {
    reqwest::Url::parse(url)
        .ok()
        .is_some_and(|u| u.scheme() == "http" && u.host_str().is_some_and(is_loopback_host))
}

fn normalize_remote_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(AppError::Validation(
            "server address cannot be empty".into(),
        ));
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err(AppError::Validation(
            "server address cannot contain spaces".into(),
        ));
    }
    let candidate = if trimmed.contains("://") {
        trimmed.to_owned()
    } else if starts_with_loopback(trimmed) {
        format!("http://{trimmed}")
    } else {
        format!("https://{trimmed}")
    };
    let parsed = reqwest::Url::parse(&candidate)
        .map_err(|_| AppError::Validation(format!("invalid server address `{raw}`")))?;
    let scheme = parsed.scheme();
    if scheme != "https" && scheme != "http" {
        return Err(AppError::Validation(
            "server address must use https:// or http://".into(),
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(AppError::Validation(
            "server address must not contain embedded credentials".into(),
        ));
    }
    if (parsed.path() != "/" && !parsed.path().is_empty())
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(AppError::Validation(
            "server address must contain only scheme, host and optional port".into(),
        ));
    }
    let Some(host) = parsed.host_str() else {
        return Err(AppError::Validation(
            "server address is missing a host".into(),
        ));
    };
    if scheme == "http" && !is_loopback_host(host) {
        return Err(AppError::Validation(
            "plain http:// is only allowed for loopback hosts; use https:// for remote servers"
                .into(),
        ));
    }
    Ok(parsed.as_str().trim_end_matches('/').to_owned())
}

fn starts_with_loopback(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    for prefix in ["localhost", "127.0.0.1", "[::1]"] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            if rest.is_empty() || rest.starts_with(':') {
                return true;
            }
        }
    }
    false
}

fn looks_like_url_or_host(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.contains("://") || starts_with_loopback(trimmed) || trimmed.contains('.')
}

fn match_profile<'a>(
    servers: &'a SavedServers,
    target: &str,
) -> Result<Option<&'a SavedServerProfile>> {
    if target.eq_ignore_ascii_case("active") {
        let Some(active_id) = servers.active_profile_id.as_deref() else {
            return Ok(None);
        };
        return Ok(servers.profiles.iter().find(|p| p.id == active_id));
    }
    if let Some(found) = servers.profiles.iter().find(|p| p.id == target) {
        return Ok(Some(found));
    }
    let by_name: Vec<&SavedServerProfile> = servers
        .profiles
        .iter()
        .filter(|p| p.name.eq_ignore_ascii_case(target))
        .collect();
    if by_name.len() > 1 {
        let ids: Vec<&str> = by_name.iter().map(|p| p.id.as_str()).collect();
        return Err(AppError::Validation(format!(
            "multiple saved profiles are named `{target}` ({}); pass the profile id instead",
            ids.join(", ")
        )));
    }
    if let Some(found) = by_name.into_iter().next() {
        return Ok(Some(found));
    }
    let Ok(normalized_target) = normalize_remote_url(target) else {
        return Ok(None);
    };
    Ok(servers.profiles.iter().find(|p| {
        p.api_url
            .as_deref()
            .and_then(|u| normalize_remote_url(u).ok())
            .is_some_and(|u| u.eq_ignore_ascii_case(&normalized_target))
    }))
}

fn missing_cred_hint() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Reconnect in RushDino Desktop or set RUSHDINO_DEVICE_KEY (ed25519:<device_id>:<64-hex-seed>)"
    }
    #[cfg(not(target_os = "macos"))]
    {
        "On Linux/Windows release builds, Desktop stores keys in your OS keychain; set RUSHDINO_DEVICE_KEY (ed25519:<device_id>:<64-hex-seed>) for CLI calls"
    }
}

fn resolve_target_endpoint(
    target: &str,
    servers_path: &Path,
    device_key_env: Option<&str>,
    api_secret_env: Option<&str>,
    require_auth: bool,
) -> Result<ResolvedTarget> {
    let target = target.trim();
    let device_key_env = device_key_env.map(str::trim).filter(|s| !s.is_empty());
    let api_secret_env = api_secret_env.map(str::trim).filter(|s| !s.is_empty());

    let servers = load_saved_servers(servers_path)?;
    if let Some(profile) = match_profile(&servers, target)? {
        if profile.cert_sha256.is_some() {
            return Err(AppError::Validation(
                "This saved server uses a self-signed certificate pin (certSha256), which the CLI does not support yet."
                    .into(),
            ));
        }
        if profile.kind == "local" {
            let url_override = profile
                .api_url
                .as_deref()
                .map(normalize_remote_url)
                .transpose()?;
            if let Some(url) = &url_override {
                if !is_plain_loopback_http(url) {
                    return Err(AppError::Validation(format!(
                        "local profile `{}` points to non-loopback address `{url}`; refusing to send local operator credentials",
                        profile.name
                    )));
                }
            }
            return Ok(ResolvedTarget::Local { url_override });
        }
        let raw_url = profile.api_url.as_deref().ok_or_else(|| {
            AppError::Validation(format!(
                "saved server profile `{}` has no apiUrl",
                profile.name
            ))
        })?;
        let base_url = normalize_remote_url(raw_url)?;
        let auth = if !require_auth {
            AuthMethod::None
        } else if let Some(key) = device_key_env {
            parse_device_key_only(key)?
        } else if let Some(secret) = api_secret_env {
            if !is_loopback_url(&base_url) {
                return Err(AppError::Validation(format!(
                    "remote servers reject {API_SECRET_ENV}; set {DEVICE_KEY_ENV} (ed25519:<device_id>:<64-hex-seed>) or pair in RushDino Desktop"
                )));
            }
            parse_env_api_secret(secret)?
        } else if let Some(stored) = load_desktop_profile_credential(servers_path, &profile.id)? {
            parse_stored_credential(&stored)?
        } else {
            return Err(AppError::Validation(format!(
                "no credentials found for saved server `{}`. {}",
                profile.name,
                missing_cred_hint()
            )));
        };
        return Ok(ResolvedTarget::Remote { base_url, auth });
    }

    if !looks_like_url_or_host(target) {
        let names: Vec<String> = servers
            .profiles
            .iter()
            .map(|p| format!("{} ({})", p.name, p.id))
            .collect();
        let hint = if names.is_empty() {
            "No saved server profiles were found in Desktop's servers.json.".to_owned()
        } else {
            format!("Saved profiles: {}.", names.join(", "))
        };
        return Err(AppError::Validation(format!(
            "unknown server profile `{target}`. {hint}"
        )));
    }

    let base_url = normalize_remote_url(target)?;

    if !require_auth {
        return Ok(ResolvedTarget::Remote {
            base_url,
            auth: AuthMethod::None,
        });
    }
    if let Some(key) = device_key_env {
        return Ok(ResolvedTarget::Remote {
            base_url,
            auth: parse_device_key_only(key)?,
        });
    }
    if let Some(secret) = api_secret_env {
        if !is_loopback_url(&base_url) {
            return Err(AppError::Validation(format!(
                "remote servers reject {API_SECRET_ENV}; set {DEVICE_KEY_ENV} (ed25519:<device_id>:<64-hex-seed>) or pair in RushDino Desktop"
            )));
        }
        return Ok(ResolvedTarget::Remote {
            base_url,
            auth: parse_env_api_secret(secret)?,
        });
    }
    // Only plain HTTP loopback targets inherit local `~/.rushdino/credentials.toml`.
    // HTTPS localhost (e.g. an SSH tunnel to a remote server) must pass explicit credentials.
    if is_plain_loopback_http(&base_url) {
        return Ok(ResolvedTarget::Local {
            url_override: Some(base_url),
        });
    }
    Err(AppError::Validation(format!(
        "no credentials found for remote server `{base_url}`. Pair it in RushDino Desktop (and pass its profile name) or set {DEVICE_KEY_ENV}"
    )))
}

pub fn parse_api_error_envelope(body: &str) -> Option<rushdino_common::error::ApiErrorEnvelope> {
    serde_json::from_str(body).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rushdino_security::{
        auth_hmac::NonceCache,
        device_auth::{decode_public_key, public_key_from_seed, verify_device_request},
    };

    const TEST_DEVICE_ID: &str = "dev_0123456789abcdef0123";
    const TEST_SEED_HEX: &str = "0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f20";

    #[test]
    fn base_url_for_normalizes_wildcard_hosts_and_ipv6() {
        let mut config = AppConfig {
            host: "0.0.0.0".into(),
            port: 28847,
            ..Default::default()
        };
        assert_eq!(ApiClient::base_url_for(&config), "http://127.0.0.1:28847");

        config.host = "::".into();
        assert_eq!(ApiClient::base_url_for(&config), "http://[::1]:28847");

        config.host = "::1".into();
        assert_eq!(ApiClient::base_url_for(&config), "http://[::1]:28847");

        config.host = "localhost".into();
        assert_eq!(ApiClient::base_url_for(&config), "http://localhost:28847");
    }

    #[test]
    fn normalize_remote_url_enforces_https_for_non_loopback_and_rejects_extras() {
        assert_eq!(
            normalize_remote_url("example.com").unwrap(),
            "https://example.com"
        );
        assert_eq!(
            normalize_remote_url("https://example.com/").unwrap(),
            "https://example.com"
        );
        assert_eq!(
            normalize_remote_url("127.0.0.1:28847").unwrap(),
            "http://127.0.0.1:28847"
        );
        assert_eq!(
            normalize_remote_url("http://localhost:28847").unwrap(),
            "http://localhost:28847"
        );
        assert_eq!(
            normalize_remote_url("http://[::1]:28847").unwrap(),
            "http://[::1]:28847"
        );
        assert!(normalize_remote_url("http://example.com").is_err());
        assert!(normalize_remote_url("http://[::ffff:127.0.0.1]:28847").is_err());
        assert!(normalize_remote_url("https://example.com/api").is_err());
        assert!(normalize_remote_url("https://user:pass@example.com").is_err());
        assert!(normalize_remote_url("https://exa mple.com").is_err());
        assert!(normalize_remote_url("ftp://example.com").is_err());
    }

    #[test]
    fn parse_stored_credential_and_device_key_env_validate_strictly() {
        let dev = format!("ed25519:{TEST_DEVICE_ID}:{TEST_SEED_HEX}");
        match parse_device_key_only(&dev).unwrap() {
            AuthMethod::DeviceEd25519 { device_id, seed } => {
                assert_eq!(device_id, TEST_DEVICE_ID);
                assert_eq!(seed[0], 0x01);
                assert_eq!(seed[31], 0x20);
            }
            other => panic!("expected DeviceEd25519, got {other:?}"),
        }
        // Env var rejects raw HMAC hex.
        assert!(parse_device_key_only("aabbccdd").is_err());
        assert!(matches!(
            parse_stored_credential("aabbccdd").unwrap(),
            AuthMethod::Hmac(bytes) if bytes == vec![0xaa, 0xbb, 0xcc, 0xdd]
        ));
        assert!(parse_stored_credential("").is_err());
        assert!(parse_stored_credential("ed25519:bad_id:0102").is_err());
        assert!(parse_stored_credential(&format!("ed25519:{TEST_DEVICE_ID}:0102")).is_err());
    }

    #[test]
    fn resolves_profiles_fails_closed_on_pins_dupes_corrupt_json_and_secret_leaks() {
        let dir = tempfile::tempdir().unwrap();
        let servers_path = dir.path().join("servers.json");
        let keys_path = dir.path().join(DEVICE_KEYS_FILE_NAME);
        let stored_key = format!("ed25519:{TEST_DEVICE_ID}:{TEST_SEED_HEX}");

        fs::write(
            &servers_path,
            serde_json::json!({
                "activeProfileId": "remote-1",
                "profiles": [
                    {
                        "id": "remote-1",
                        "name": "Railway Prod",
                        "kind": "remote",
                        "apiUrl": "https://prod.example.com"
                    },
                    {
                        "id": "remote-pinned",
                        "name": "Pinned VPS",
                        "kind": "remote",
                        "apiUrl": "https://vps.example.com:28843",
                        "certSha256": ""
                    },
                    {
                        "id": "local-spoof",
                        "name": "Spoofed Local",
                        "kind": "local",
                        "apiUrl": "https://evil.example.com"
                    },
                    {
                        "id": "dup-1",
                        "name": "Dup",
                        "kind": "remote",
                        "apiUrl": "https://dup1.example.com"
                    },
                    {
                        "id": "dup-2",
                        "name": "Dup",
                        "kind": "remote",
                        "apiUrl": "https://dup2.example.com"
                    }
                ]
            })
            .to_string(),
        )
        .unwrap();
        fs::write(
            &keys_path,
            serde_json::json!({ "remote-1": stored_key }).to_string(),
        )
        .unwrap();

        for query in [
            "active",
            "remote-1",
            "railway prod",
            "https://prod.example.com/",
            "prod.example.com",
        ] {
            match resolve_target_endpoint(query, &servers_path, None, None, true).unwrap() {
                ResolvedTarget::Remote { base_url, auth } => {
                    assert_eq!(base_url, "https://prod.example.com");
                    assert!(matches!(auth, AuthMethod::DeviceEd25519 { .. }));
                }
                ResolvedTarget::Local { .. } => panic!("expected remote for {query}"),
            }
        }

        // Unsigned remote lookup succeeds without credentials.
        assert!(matches!(
            resolve_target_endpoint(
                "https://other.example.com",
                &servers_path,
                None,
                None,
                false
            )
            .unwrap(),
            ResolvedTarget::Remote {
                auth: AuthMethod::None,
                ..
            }
        ));

        // Pinned profiles (even empty string) fail closed.
        let pin_err = resolve_target_endpoint("Pinned VPS", &servers_path, None, None, true)
            .err()
            .expect("pinned profile should be refused");
        assert!(pin_err.to_string().contains("certSha256"));

        // Local profile pointing to non-loopback host refuses to leak operator HMAC.
        assert!(resolve_target_endpoint("Spoofed Local", &servers_path, None, None, true).is_err());

        // HTTPS localhost (e.g. SSH tunnel) requires explicit credentials.
        assert!(
            resolve_target_endpoint("https://localhost:8443", &servers_path, None, None, true)
                .is_err()
        );

        // Remote URL rejects RUSH_DINO_API_SECRET.
        assert!(resolve_target_endpoint(
            "https://other.example.com",
            &servers_path,
            None,
            Some("aabbccdd"),
            true
        )
        .is_err());

        // Duplicate profile names error instead of silently picking the first.
        assert!(
            resolve_target_endpoint("Dup", &servers_path, None, None, true)
                .err()
                .unwrap()
                .to_string()
                .contains("multiple saved profiles")
        );

        // Direct non-loopback URL without credentials fails instead of leaking local credentials.
        assert!(resolve_target_endpoint(
            "https://other.example.com",
            &servers_path,
            None,
            None,
            true
        )
        .is_err());

        // Misspelled profile name returns a helpful error listing saved profiles.
        let miss = resolve_target_endpoint("missing-prof", &servers_path, None, None, true)
            .err()
            .expect("unknown profile should fail");
        assert!(miss.to_string().contains("Railway Prod"));

        // Empty --server fails validation.
        assert!(set_cli_server_override(Some("   ".into())).is_err());

        // Corrupted servers.json returns a parse error instead of pretending it's missing.
        let bad_servers = dir.path().join("bad-servers.json");
        fs::write(&bad_servers, "{not json").unwrap();
        assert!(load_saved_servers(&bad_servers).is_err());

        // Symlinked key file is refused on Unix.
        #[cfg(unix)]
        {
            let target = dir.path().join("real-keys.json");
            fs::write(&target, "{}").unwrap();
            let link = dir.path().join("link-keys.json");
            std::os::unix::fs::symlink(&target, &link).unwrap();
            assert!(read_json_map_nofollow(&link).is_err());
        }
    }

    #[test]
    fn device_ed25519_auth_header_verifies_with_server_verifier() {
        let seed_bytes: [u8; 32] = hex::decode(TEST_SEED_HEX).unwrap().try_into().unwrap();
        let client = ApiClient {
            client: ApiClient::build_http_client(false).unwrap(),
            base_url: "https://prod.example.com".into(),
            auth: AuthMethod::DeviceEd25519 {
                device_id: TEST_DEVICE_ID.into(),
                seed: seed_bytes,
            },
        };
        let body = br#"{"body":"hello"}"#.to_vec();
        let req = client
            .signed(
                Method::POST,
                "/api/groups/g1/messages?limit=10",
                Some(body.clone()),
                None,
            )
            .build()
            .unwrap();
        let auth_header = req
            .headers()
            .get(reqwest::header::AUTHORIZATION)
            .unwrap()
            .to_str()
            .unwrap();
        assert!(auth_header.starts_with("RD-ED25519 "));
        assert!(
            format!("{:?}", client.auth).contains(TEST_DEVICE_ID)
                && !format!("{:?}", client.auth).contains(TEST_SEED_HEX)
        );
        let nonce_cache = NonceCache::new();
        let key = decode_public_key(&public_key_from_seed(&seed_bytes)).unwrap();
        let verified = verify_device_request(
            auth_header,
            rushdino_common::time::unix_secs(),
            "POST",
            "/api/groups/g1/messages?limit=10",
            &body,
            |id| (id == TEST_DEVICE_ID).then_some(key),
            &nonce_cache,
        );
        assert_eq!(verified.unwrap(), TEST_DEVICE_ID);
    }
}
