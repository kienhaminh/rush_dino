//! Automatic local CLI provider discovery (`codex`, `claude`, `agy`, `opencode`) and
//! official CLI subscription quota readers. Never extracts tokens or calls unofficial endpoints.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    process::{Output, Stdio},
    sync::OnceLock,
    time::{Duration, Instant},
};

use chrono::{DateTime, SecondsFormat, Utc};
use futures::future;
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, AppError, Result,
};
use rushdino_providers::{
    catalog::{
        context_window_for_model, get_static_models, is_choosable, DEFAULT_ANTHROPIC_MODEL,
        DEFAULT_MAIN_MODEL,
    },
    subscription_quota::{QuotaCredits, QuotaWindow, SubscriptionQuotaSnapshot},
    types::{CliBackendKind, ModelInfo, ProviderConfig},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::{Mutex, RwLock, Semaphore},
};

use crate::local_cli::LocalCliProbe;

const PROBE_TTL: Duration = Duration::from_secs(60);
const VERSION_TIMEOUT: Duration = Duration::from_secs(5);
const PROBE_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CliAuthState {
    Ready,
    NeedsLogin,
    NotInstalled,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliModelEntry {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliProviderStatus {
    pub id: String,
    pub name: String,
    pub binary: String,
    pub installed: bool,
    pub path: Option<String>,
    pub version: Option<String>,
    pub auth_state: CliAuthState,
    pub auth_method: Option<String>,
    pub account: Option<String>,
    pub plan: Option<String>,
    pub login_command: String,
    /// The vendor's official install command, the one `POST /api/providers/clis/:cli/install`
    /// runs; none where the server cannot install it (Windows).
    #[serde(default)]
    pub install_command: Option<String>,
    /// The vendor's page on installing and signing in to it.
    #[serde(default)]
    pub install_guide: Option<String>,
    /// The server can run its sign-in and hand the desktop the page to open
    /// (`POST /api/providers/clis/:cli/sign-in`).
    #[serde(default)]
    pub sign_in_from_app: bool,
    pub note: Option<String>,
    pub models: Vec<CliModelEntry>,
    pub observed_at: String,
}

#[derive(Clone, PartialEq, Eq)]
struct ProbeKey {
    home: PathBuf,
    search_dirs: Vec<PathBuf>,
}

impl ProbeKey {
    fn from_probe(probe: &LocalCliProbe) -> Self {
        Self {
            home: probe.home.clone(),
            search_dirs: probe.search_dirs.clone(),
        }
    }
}

#[derive(Default)]
pub(crate) struct CliProvidersCache {
    entries: RwLock<Option<(Instant, ProbeKey, Vec<CliProviderStatus>)>>,
    single_entries: RwLock<HashMap<String, (Instant, ProbeKey, CliProviderStatus)>>,
    refresh_lock: Mutex<()>,
    claude_supported_models: Mutex<Option<ClaudeModelList>>,
}

struct ClaudeModelList {
    observed: Instant,
    key: ProbeKey,
    binary: PathBuf,
    models: Vec<CliModelEntry>,
}

impl CliProvidersCache {
    async fn claude_supported_models(
        &self,
        probe: &LocalCliProbe,
        bin: &Path,
    ) -> Result<Vec<CliModelEntry>> {
        let key = ProbeKey::from_probe(probe);
        let mut cache = self.claude_supported_models.lock().await;
        if let Some(entry) = cache.as_ref() {
            if entry.observed.elapsed() < PROBE_TTL && entry.key == key && entry.binary == bin {
                return Ok(entry.models.clone());
            }
        }
        let models = fetch_claude_models(bin, &probe.home).await?;
        *cache = Some(ClaudeModelList {
            observed: Instant::now(),
            key,
            binary: bin.to_owned(),
            models: models.clone(),
        });
        Ok(models)
    }
    pub(crate) async fn cached_or_probe(&self, probe: &LocalCliProbe) -> Vec<CliProviderStatus> {
        let key = ProbeKey::from_probe(probe);
        if let Some((observed, cached_key, cached)) = self.entries.read().await.as_ref() {
            if observed.elapsed() < PROBE_TTL && *cached_key == key {
                return cached.clone();
            }
        }
        self.refresh(probe, false).await
    }

    pub(crate) async fn cached_or_probe_one(
        &self,
        probe: &LocalCliProbe,
        cli_id: &str,
    ) -> Option<CliProviderStatus> {
        let key = ProbeKey::from_probe(probe);
        if let Some((observed, cached_key, cached)) = self.entries.read().await.as_ref() {
            if observed.elapsed() < PROBE_TTL && *cached_key == key {
                return cached.iter().find(|s| s.id == cli_id).cloned();
            }
        }
        if let Some((observed, cached_key, cached)) = self.single_entries.read().await.get(cli_id) {
            if observed.elapsed() < PROBE_TTL && *cached_key == key {
                return Some(cached.clone());
            }
        }
        let _guard = self.refresh_lock.lock().await;
        if let Some((observed, cached_key, cached)) = self.entries.read().await.as_ref() {
            if observed.elapsed() < PROBE_TTL && *cached_key == key {
                return cached.iter().find(|s| s.id == cli_id).cloned();
            }
        }
        if let Some((observed, cached_key, cached)) = self.single_entries.read().await.get(cli_id) {
            if observed.elapsed() < PROBE_TTL && *cached_key == key {
                return Some(cached.clone());
            }
        }
        let fresh = detect_provider(probe, cli_id).await?;
        self.single_entries
            .write()
            .await
            .insert(cli_id.to_owned(), (Instant::now(), key, fresh.clone()));
        Some(fresh)
    }

    pub(crate) async fn force_refresh(&self, probe: &LocalCliProbe) -> Vec<CliProviderStatus> {
        *self.claude_supported_models.lock().await = None;
        self.refresh(probe, true).await
    }

    async fn refresh(&self, probe: &LocalCliProbe, force: bool) -> Vec<CliProviderStatus> {
        let _guard = self.refresh_lock.lock().await;
        let key = ProbeKey::from_probe(probe);
        if !force {
            if let Some((observed, cached_key, cached)) = self.entries.read().await.as_ref() {
                if observed.elapsed() < PROBE_TTL && *cached_key == key {
                    return cached.clone();
                }
            }
        }
        let fresh = detect_all_providers(probe).await;
        let now = Instant::now();
        {
            let mut single = self.single_entries.write().await;
            single.clear();
            for item in &fresh {
                single.insert(item.id.clone(), (now, key.clone(), item.clone()));
            }
        }
        *self.entries.write().await = Some((now, key, fresh.clone()));
        fresh
    }
}

fn probe_semaphore() -> &'static Semaphore {
    static SEM: OnceLock<Semaphore> = OnceLock::new();
    SEM.get_or_init(|| Semaphore::new(4))
}

fn cli_command(bin: &Path, home: &Path) -> Command {
    let mut cmd = Command::new(bin);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .env("NO_COLOR", "1");
    if !home.as_os_str().is_empty() {
        cmd.env("HOME", home);
    }
    cmd
}

async fn run_cli(bin: &Path, home: &Path, args: &[&str], timeout: Duration) -> Result<Output> {
    let _permit = probe_semaphore()
        .acquire()
        .await
        .map_err(|_| AppError::Provider("CLI probe semaphore closed".into()))?;
    let mut cmd = cli_command(bin, home);
    cmd.args(args);
    match tokio::time::timeout(timeout, cmd.output()).await {
        Ok(Ok(output)) => Ok(output),
        Ok(Err(err)) => Err(AppError::Provider(format!("Failed to launch CLI: {err}"))),
        Err(_) => Err(AppError::Provider(format!(
            "CLI timed out after {}s",
            timeout.as_secs()
        ))),
    }
}

async fn probe_version(bin: &Path, home: &Path) -> Option<String> {
    let out = run_cli(bin, home, &["--version"], VERSION_TIMEOUT)
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    first_non_empty_line(&out.stdout)
}

fn first_non_empty_line(bytes: &[u8]) -> Option<String> {
    String::from_utf8_lossy(bytes)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
}

fn extract_json_object(bytes: &[u8]) -> Option<Value> {
    let text = String::from_utf8_lossy(bytes);
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    (start < end)
        .then(|| serde_json::from_str::<Value>(&text[start..=end]).ok())
        .flatten()
}

pub(crate) async fn detect_provider(
    probe: &LocalCliProbe,
    cli_id: &str,
) -> Option<CliProviderStatus> {
    match cli_id {
        "codex" => Some(probe_codex(probe.locate_codex(), &probe.home).await),
        "claude" => Some(probe_claude(probe.locate_claude(), &probe.home).await),
        "antigravity" => Some(probe_antigravity(probe.locate_antigravity(), &probe.home).await),
        "opencode" => Some(probe_opencode(probe.locate_opencode(), &probe.home).await),
        _ => None,
    }
}

pub(crate) async fn detect_all_providers(probe: &LocalCliProbe) -> Vec<CliProviderStatus> {
    let (codex, claude, antigravity, opencode) = tokio::join!(
        probe_codex(probe.locate_codex(), &probe.home),
        probe_claude(probe.locate_claude(), &probe.home),
        probe_antigravity(probe.locate_antigravity(), &probe.home),
        probe_opencode(probe.locate_opencode(), &probe.home),
    );
    vec![codex, claude, antigravity, opencode]
}

fn base_status(
    id: &str,
    name: &str,
    binary: &str,
    login_command: &str,
    bin: Option<&Path>,
) -> CliProviderStatus {
    CliProviderStatus {
        id: id.to_owned(),
        name: name.to_owned(),
        binary: binary.to_owned(),
        installed: bin.is_some(),
        path: bin.map(|p| p.to_string_lossy().into_owned()),
        version: None,
        auth_state: if bin.is_some() {
            CliAuthState::Unknown
        } else {
            CliAuthState::NotInstalled
        },
        auth_method: None,
        account: None,
        plan: None,
        login_command: login_command.to_owned(),
        install_command: crate::cli_setup::install_command(id),
        install_guide: crate::cli_setup::install_guide(id).map(str::to_owned),
        sign_in_from_app: crate::cli_setup::signs_in_from_app(id),
        note: None,
        models: Vec::new(),
        observed_at: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
    }
}

// --- Codex ---

async fn probe_codex(bin: Option<PathBuf>, home: &Path) -> CliProviderStatus {
    let mut status = base_status(
        "codex",
        "OpenAI Codex",
        "codex",
        "codex login",
        bin.as_deref(),
    );
    let Some(bin) = bin else {
        return status;
    };

    let (version, auth_out) = tokio::join!(
        probe_version(&bin, home),
        run_cli(&bin, home, &["login", "status"], PROBE_TIMEOUT),
    );
    status.version = version;

    match auth_out {
        Ok(out) => {
            let parsed = parse_codex_login_status(out.status.code(), &out.stdout, &out.stderr);
            status.auth_state = parsed.auth_state;
            status.auth_method = parsed.auth_method;
            status.account = parsed.account;
            status.note = parsed.note;
        }
        Err(err) => {
            status.auth_state = CliAuthState::Unknown;
            status.note = Some(err.to_string());
        }
    }

    if status.auth_state == CliAuthState::Ready {
        match codex_app_server_request(&bin, home, "model/list", json!({})).await {
            Ok(result) => status.models = parse_codex_model_list(&result),
            Err(err) => {
                if status.note.is_none() {
                    status.note = Some(err.to_string());
                }
            }
        }
    }

    status
}

pub(crate) struct CodexAuthParsed {
    pub auth_state: CliAuthState,
    pub auth_method: Option<String>,
    pub account: Option<String>,
    pub note: Option<String>,
}

pub(crate) fn parse_codex_login_status(
    exit_code: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
) -> CodexAuthParsed {
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(stdout),
        String::from_utf8_lossy(stderr)
    );
    let trimmed = combined.trim();
    let lower = trimmed.to_ascii_lowercase();

    if exit_code == Some(0) && lower.contains("logged in") {
        let is_api_key = lower.contains("api key");
        let auth_method = Some(if is_api_key { "api_key" } else { "oauth" }.to_owned());
        let account = lower.contains("chatgpt").then(|| "ChatGPT".to_owned());
        return CodexAuthParsed {
            auth_state: CliAuthState::Ready,
            auth_method,
            account,
            note: None,
        };
    }

    if lower.contains("not logged")
        || lower.contains("logged out")
        || lower.contains("sign in")
        || matches!(exit_code, Some(0 | 1))
    {
        return CodexAuthParsed {
            auth_state: CliAuthState::NeedsLogin,
            auth_method: None,
            account: None,
            note: (!trimmed.is_empty()).then(|| trimmed.lines().next().unwrap_or("").to_owned()),
        };
    }

    CodexAuthParsed {
        auth_state: CliAuthState::Unknown,
        auth_method: None,
        account: None,
        note: (!trimmed.is_empty()).then(|| trimmed.lines().next().unwrap_or("").to_owned()),
    }
}

pub(crate) fn parse_codex_model_list(result: &Value) -> Vec<CliModelEntry> {
    let Some(data) = result.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut entries: Vec<_> = data
        .iter()
        .filter(|m| !m.get("hidden").and_then(Value::as_bool).unwrap_or(false))
        .filter_map(|m| {
            let id = m
                .get("model")
                .or_else(|| m.get("id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())?
                .to_owned();
            if !is_choosable(&Provider::OpenAI, &id) {
                return None;
            }
            let label = m
                .get("displayName")
                .or_else(|| m.get("display_name"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|label| !label.is_empty())
                .map(str::to_owned);
            let is_default = m
                .get("isDefault")
                .or_else(|| m.get("is_default"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            Some((is_default, CliModelEntry { id, label }))
        })
        .collect();
    entries.sort_by_key(|(is_default, _)| !is_default);
    entries.into_iter().map(|(_, entry)| entry).collect()
}

async fn codex_app_server_request(
    bin: &Path,
    home: &Path,
    method: &str,
    params: Value,
) -> Result<Value> {
    let _permit = probe_semaphore()
        .acquire()
        .await
        .map_err(|_| AppError::Provider("CLI probe semaphore closed".into()))?;
    let mut cmd = cli_command(bin, home);
    cmd.arg("app-server")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd
        .spawn()
        .map_err(|e| AppError::Provider(format!("Failed to launch codex app-server: {e}")))?;

    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill().await;
        return Err(AppError::Provider(
            "codex app-server stdio pipes were unavailable".into(),
        ));
    };
    let mut lines = BufReader::new(stdout).lines();

    let result = tokio::time::timeout(PROBE_TIMEOUT, async {
        send_json_line(
            &mut stdin,
            &json!({
                "id": 1,
                "method": "initialize",
                "params": {
                    "clientInfo": {
                        "name": "rushdino",
                        "title": "RushDino",
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                    "capabilities": { "experimentalApi": true },
                }
            }),
        )
        .await?;
        let _init = recv_jsonrpc_id(&mut lines, 1).await?;
        send_json_line(&mut stdin, &json!({ "method": "initialized" })).await?;
        send_json_line(
            &mut stdin,
            &json!({
                "id": 2,
                "method": method,
                "params": params,
            }),
        )
        .await?;
        recv_jsonrpc_id(&mut lines, 2).await
    })
    .await;

    let _ = child.kill().await;
    let _ = child.wait().await;

    let response =
        result.map_err(|_| AppError::Provider("codex app-server timed out".into()))??;
    if let Some(err) = response.get("error") {
        let message = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("unknown JSON-RPC error");
        return Err(AppError::Provider(format!("Codex RPC error: {message}")));
    }
    Ok(response.get("result").cloned().unwrap_or(Value::Null))
}

async fn send_json_line(stdin: &mut tokio::process::ChildStdin, value: &Value) -> Result<()> {
    let mut line = value.to_string();
    line.push('\n');
    stdin
        .write_all(line.as_bytes())
        .await
        .map_err(|e| AppError::Provider(format!("Failed writing to CLI stdin: {e}")))
}

async fn recv_jsonrpc_id(
    lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    id: u64,
) -> Result<Value> {
    while let Ok(Some(line)) = lines.next_line().await {
        if let Ok(val) = serde_json::from_str::<Value>(&line) {
            if val.get("id").and_then(Value::as_u64) == Some(id) {
                return Ok(val);
            }
        }
    }
    Err(AppError::Provider("Codex closed before replying".into()))
}

pub(crate) async fn fetch_codex_quota(
    bin: &Path,
    home: &Path,
) -> Result<SubscriptionQuotaSnapshot> {
    let result =
        codex_app_server_request(bin, home, "account/rateLimits/read", Value::Null).await?;
    parse_codex_cli_rate_limits(&result)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodexRateLimitsResponse {
    #[serde(default)]
    rate_limits: Option<CodexRateLimitBucket>,
    #[serde(default)]
    rate_limits_by_limit_id: Option<HashMap<String, CodexRateLimitBucket>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodexRateLimitBucket {
    #[serde(default)]
    limit_id: Option<String>,
    #[serde(default)]
    limit_name: Option<String>,
    #[serde(default)]
    primary: Option<CodexRateLimitWindow>,
    #[serde(default)]
    secondary: Option<CodexRateLimitWindow>,
    #[serde(default)]
    credits: Option<CodexCreditsPayload>,
    #[serde(default)]
    plan_type: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodexRateLimitWindow {
    used_percent: f64,
    #[serde(default)]
    window_duration_mins: Option<i64>,
    #[serde(default)]
    resets_at: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodexCreditsPayload {
    #[serde(default)]
    has_credits: Option<bool>,
    #[serde(default)]
    unlimited: Option<bool>,
    #[serde(default)]
    balance: Option<Value>,
}

pub(crate) fn parse_codex_cli_rate_limits(result: &Value) -> Result<SubscriptionQuotaSnapshot> {
    let parsed: CodexRateLimitsResponse = serde_json::from_value(result.clone()).map_err(|e| {
        AppError::Provider(format!(
            "Codex returned an unreadable rate-limit response: {e}"
        ))
    })?;
    let Some(main) = parsed.rate_limits else {
        return Err(AppError::Provider(
            "Codex reported no rate limits for the signed-in account".into(),
        ));
    };

    let mut windows = Vec::new();
    append_codex_bucket(&mut windows, "codex", None, &main);

    if let Some(by_id) = parsed.rate_limits_by_limit_id {
        let mut keys: Vec<_> = by_id.keys().cloned().collect();
        keys.sort();
        for key in keys {
            if main.limit_id.as_deref() == Some(key.as_str()) {
                continue;
            }
            if let Some(bucket) = by_id.get(&key) {
                let prefix = bucket
                    .limit_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(key.as_str());
                let bucket_id = bucket
                    .limit_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(key.as_str());
                append_codex_bucket(&mut windows, bucket_id, Some(prefix), bucket);
            }
        }
    }

    let credits = main.credits.and_then(|c| {
        let has_credits = c.has_credits.unwrap_or(false);
        let unlimited = c.unlimited.unwrap_or(false);
        let balance = c.balance.as_ref().and_then(parse_number_value);
        if !has_credits && !unlimited && balance.is_none() {
            return None;
        }
        Some(QuotaCredits {
            has_credits: has_credits || balance.is_some_and(|b| b > 0.0),
            unlimited,
            balance,
            used: None,
            limit: None,
            unit: balance.map(|_| "credits".to_owned()),
        })
    });

    Ok(SubscriptionQuotaSnapshot {
        plan_type: main.plan_type.map(|p| codex_plan_label(&p)),
        windows,
        credits,
    })
}

fn append_codex_bucket(
    windows: &mut Vec<QuotaWindow>,
    id_prefix: &str,
    name_prefix: Option<&str>,
    bucket: &CodexRateLimitBucket,
) {
    for (slot, window) in [
        ("primary", &bucket.primary),
        ("secondary", &bucket.secondary),
    ] {
        let Some(window) = window else {
            continue;
        };
        if !window.used_percent.is_finite() {
            continue;
        }
        let used_percent = window.used_percent.clamp(0.0, 100.0);
        let period = window
            .window_duration_mins
            .filter(|m| *m > 0)
            .map(duration_label)
            .unwrap_or_else(|| slot.to_owned());
        let label = match name_prefix {
            Some(prefix) => format!("{prefix} {period}"),
            None => period,
        };
        let resets_at = window
            .resets_at
            .filter(|ts| *ts > 0)
            .and_then(format_epoch_utc);
        windows.push(QuotaWindow {
            id: format!("{id_prefix}.{slot}"),
            label,
            used_percent,
            window_duration_mins: window.window_duration_mins.filter(|m| *m > 0),
            resets_at,
        });
    }
}

fn codex_plan_label(plan: &str) -> String {
    match plan.trim().to_ascii_lowercase().as_str() {
        "plus" => "Plus".to_owned(),
        "prolite" => "Pro 100".to_owned(),
        "pro" => "Pro 200".to_owned(),
        "promax" => "Pro 500".to_owned(),
        "team" => "Team".to_owned(),
        "enterprise" => "Enterprise".to_owned(),
        other => other.to_owned(),
    }
}

// --- Claude Code ---

async fn probe_claude(bin: Option<PathBuf>, home: &Path) -> CliProviderStatus {
    let mut status = base_status(
        "claude",
        "Claude Code",
        "claude",
        "claude auth login",
        bin.as_deref(),
    );
    let Some(bin) = bin else {
        return status;
    };

    let (version, auth_out) = tokio::join!(
        probe_version(&bin, home),
        run_cli(&bin, home, &["auth", "status", "--json"], PROBE_TIMEOUT),
    );
    status.version = version;

    match auth_out {
        Ok(out) => {
            let parsed = parse_claude_auth_status(out.status.code(), &out.stdout, &out.stderr);
            status.auth_state = parsed.auth_state;
            status.auth_method = parsed.auth_method;
            status.account = parsed.account;
            status.plan = parsed.plan;
            status.note = parsed.note;
        }
        Err(err) => {
            status.auth_state = CliAuthState::Unknown;
            status.note = Some(err.to_string());
        }
    }

    if status.auth_state == CliAuthState::Ready {
        status.models = rushdino_providers::catalog::get_static_models(
            rushdino_common::config::Provider::Anthropic,
        )
        .into_iter()
        .map(|m| CliModelEntry {
            id: m.id,
            label: m.name,
        })
        .collect();
    }

    status
}

pub(crate) struct ClaudeAuthParsed {
    pub auth_state: CliAuthState,
    pub auth_method: Option<String>,
    pub account: Option<String>,
    pub plan: Option<String>,
    pub note: Option<String>,
}

pub(crate) fn parse_claude_auth_status(
    exit_code: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
) -> ClaudeAuthParsed {
    let Some(json) = extract_json_object(stdout) else {
        let stderr_msg = first_non_empty_line(stderr);
        return ClaudeAuthParsed {
            auth_state: if matches!(exit_code, Some(1)) {
                CliAuthState::NeedsLogin
            } else {
                CliAuthState::Unknown
            },
            auth_method: None,
            account: None,
            plan: None,
            note: stderr_msg,
        };
    };

    let logged_in = json.get("loggedIn").and_then(Value::as_bool);
    let auth_state = match logged_in {
        Some(true) => CliAuthState::Ready,
        Some(false) => CliAuthState::NeedsLogin,
        None => CliAuthState::Unknown,
    };

    let auth_method = json.get("authMethod").and_then(Value::as_str).map(|raw| {
        match raw.trim().to_ascii_lowercase().as_str() {
            "oauth" | "claude.ai" => "oauth".to_owned(),
            "api-key" | "api_key" | "apikey" | "api_key_helper" => "api_key".to_owned(),
            other => other.to_owned(),
        }
    });

    let account = non_empty_str(&json, "email");
    let plan = non_empty_str(&json, "planTier")
        .or_else(|| non_empty_str(&json, "subscriptionType"))
        .map(|p| format_claude_plan(&p));

    ClaudeAuthParsed {
        auth_state,
        auth_method,
        account,
        plan,
        note: None,
    }
}

fn format_claude_plan(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "max_5x" => "Max (5x)".to_owned(),
        "max_20x" => "Max (20x)".to_owned(),
        "max" => "Max".to_owned(),
        "pro" => "Pro".to_owned(),
        "team" => "Team".to_owned(),
        "enterprise" => "Enterprise".to_owned(),
        other => other.to_owned(),
    }
}

pub(crate) async fn fetch_claude_quota(
    bin: &Path,
    home: &Path,
) -> Result<SubscriptionQuotaSnapshot> {
    let payload = claude_control_request(bin, home, "get_usage").await?;
    parse_claude_cli_usage(&payload)
}

async fn fetch_claude_models(bin: &Path, home: &Path) -> Result<Vec<CliModelEntry>> {
    let payload = claude_control_request(bin, home, "initialize").await?;
    let models = payload
        .get("models")
        .and_then(Value::as_array)
        .ok_or_else(|| AppError::Provider("Claude Code did not return supported models".into()))?;
    let mut entries: Vec<CliModelEntry> = models
        .iter()
        .filter_map(|model| {
            let id = model.get("value")?.as_str()?.trim();
            if id.is_empty() {
                return None;
            }
            Some(CliModelEntry {
                id: id.to_owned(),
                label: model
                    .get("displayName")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            })
        })
        .collect();
    entries.sort_by_key(|entry| entry.id != "default");
    Ok(entries)
}

async fn claude_control_request(bin: &Path, home: &Path, subtype: &str) -> Result<Value> {
    let request_id = if subtype == "get_usage" {
        "rushdino_usage"
    } else {
        "rushdino_control"
    };
    let _permit = probe_semaphore()
        .acquire()
        .await
        .map_err(|_| AppError::Provider("CLI probe semaphore closed".into()))?;
    let mut cmd = cli_command(bin, home);
    cmd.args([
        "--print",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());

    let mut child = cmd
        .spawn()
        .map_err(|e| AppError::Provider(format!("Failed to launch claude control channel: {e}")))?;

    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill().await;
        return Err(AppError::Provider(
            "claude stdio pipes were unavailable".into(),
        ));
    };
    let mut lines = BufReader::new(stdout).lines();

    let reply = tokio::time::timeout(PROBE_TIMEOUT, async {
        send_json_line(
            &mut stdin,
            &json!({
                "type": "control_request",
                "request_id": request_id,
                "request": {
                    "subtype": subtype,
                    "skip_behaviors": true,
                }
            }),
        )
        .await?;
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(val) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if val.get("type").and_then(Value::as_str) != Some("control_response") {
                continue;
            }
            let Some(resp) = val.get("response") else {
                continue;
            };
            if resp.get("request_id").and_then(Value::as_str) != Some(request_id) {
                continue;
            }
            return Ok(resp.clone());
        }
        Err(AppError::Provider(
            "Claude Code closed before returning control response".into(),
        ))
    })
    .await;

    let _ = child.kill().await;
    let _ = child.wait().await;

    let resp =
        reply.map_err(|_| AppError::Provider("Claude Code control request timed out".into()))??;
    if resp.get("subtype").and_then(Value::as_str) != Some("success") {
        let message = resp
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("Claude Code control request failed");
        return Err(AppError::Provider(message.to_owned()));
    }
    Ok(resp.get("response").cloned().unwrap_or(Value::Null))
}

#[derive(Deserialize)]
struct ClaudeGetUsage {
    #[serde(default)]
    rate_limits_available: bool,
    #[serde(default)]
    subscription_type: Option<String>,
    #[serde(default)]
    rate_limits: Option<ClaudeRateLimits>,
}

#[derive(Deserialize)]
struct ClaudeRateLimits {
    #[serde(default)]
    five_hour: Option<ClaudeUsageWindow>,
    #[serde(default)]
    seven_day: Option<ClaudeUsageWindow>,
    #[serde(default)]
    seven_day_opus: Option<ClaudeUsageWindow>,
    #[serde(default)]
    seven_day_sonnet: Option<ClaudeUsageWindow>,
    #[serde(default)]
    model_scoped: Option<Vec<ClaudeModelWindow>>,
    #[serde(default)]
    extra_usage: Option<ClaudeExtraUsage>,
}

#[derive(Deserialize)]
struct ClaudeUsageWindow {
    #[serde(default)]
    utilization: Option<f64>,
    #[serde(default)]
    resets_at: Option<String>,
}

#[derive(Deserialize)]
struct ClaudeModelWindow {
    display_name: String,
    #[serde(flatten)]
    window: ClaudeUsageWindow,
}

#[derive(Deserialize)]
struct ClaudeExtraUsage {
    #[serde(default)]
    is_enabled: Option<bool>,
    #[serde(default)]
    monthly_limit: Option<f64>,
    #[serde(default)]
    used_credits: Option<f64>,
}

pub(crate) fn parse_claude_cli_usage(payload: &Value) -> Result<SubscriptionQuotaSnapshot> {
    let usage: ClaudeGetUsage = serde_json::from_value(payload.clone()).map_err(|e| {
        AppError::Provider(format!("Claude Code returned unreadable quota JSON: {e}"))
    })?;
    let plan_type = usage.subscription_type.clone();
    if !usage.rate_limits_available {
        return Err(AppError::Provider(
            "Subscription rate limits are unavailable on this Claude Code account".into(),
        ));
    }
    let Some(limits) = usage.rate_limits else {
        return Err(AppError::Provider(
            "Claude Code couldn't reach claude.ai for this plan's limits".into(),
        ));
    };

    let mut windows = Vec::new();
    for (id, label, mins, window) in [
        ("anthropic.five_hour", "5-hour", 300_i64, limits.five_hour),
        ("anthropic.seven_day", "7-day", 10080_i64, limits.seven_day),
        (
            "anthropic.seven_day_opus",
            "7-day Opus",
            10080_i64,
            limits.seven_day_opus,
        ),
        (
            "anthropic.seven_day_sonnet",
            "7-day Sonnet",
            10080_i64,
            limits.seven_day_sonnet,
        ),
    ] {
        let Some(win) = window else {
            continue;
        };
        let Some(utilization) = win.utilization.filter(|v| v.is_finite()) else {
            continue;
        };
        windows.push(QuotaWindow {
            id: id.to_owned(),
            label: label.to_owned(),
            used_percent: utilization.clamp(0.0, 100.0),
            window_duration_mins: Some(mins),
            resets_at: win.resets_at.as_deref().and_then(format_rfc3339_utc),
        });
    }

    for row in limits.model_scoped.into_iter().flatten() {
        let Some(utilization) = row.window.utilization.filter(|v| v.is_finite()) else {
            continue;
        };
        let slug: String = row
            .display_name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect();
        windows.push(QuotaWindow {
            id: format!("anthropic.model.{slug}"),
            label: row.display_name,
            used_percent: utilization.clamp(0.0, 100.0),
            window_duration_mins: Some(10080),
            resets_at: row.window.resets_at.as_deref().and_then(format_rfc3339_utc),
        });
    }

    let credits = limits.extra_usage.and_then(|extra| {
        if !extra.is_enabled.unwrap_or(false) {
            return None;
        }
        let used = extra
            .used_credits
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(|cents| cents / 100.0);
        let limit = extra
            .monthly_limit
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(|cents| cents / 100.0);
        let balance = match (limit, used) {
            (Some(l), Some(u)) => Some((l - u).max(0.0)),
            _ => None,
        };
        Some(QuotaCredits {
            has_credits: balance.is_none_or(|b| b > 0.0),
            unlimited: limit.is_none(),
            balance,
            used,
            limit,
            unit: Some("usd".to_owned()),
        })
    });

    Ok(SubscriptionQuotaSnapshot {
        plan_type,
        windows,
        credits,
    })
}

// --- Google Antigravity (`agy`) ---

async fn probe_antigravity(bin: Option<PathBuf>, home: &Path) -> CliProviderStatus {
    let mut status = base_status(
        "antigravity",
        "Google Antigravity",
        "agy",
        "agy",
        bin.as_deref(),
    );
    let Some(bin) = bin else {
        return status;
    };

    let (version, models_out) = tokio::join!(
        probe_version(&bin, home),
        run_cli(&bin, home, &["models"], PROBE_TIMEOUT),
    );
    status.version = version;

    match models_out {
        Ok(out) if out.status.success() => {
            let models = parse_agy_models(&String::from_utf8_lossy(&out.stdout));
            if models.is_empty() {
                status.auth_state = CliAuthState::NeedsLogin;
                status.note = Some("Sign in with `agy` to access Antigravity models.".to_owned());
            } else {
                status.auth_state = CliAuthState::Ready;
                status.auth_method = Some("oauth".to_owned());
                status.models = models;
            }
        }
        Ok(out) => {
            let err_text = format!(
                "{}\n{}",
                String::from_utf8_lossy(&out.stderr),
                String::from_utf8_lossy(&out.stdout)
            );
            let lower = err_text.to_ascii_lowercase();
            status.auth_state =
                if lower.contains("sign in") || lower.contains("login") || lower.contains("auth") {
                    CliAuthState::NeedsLogin
                } else {
                    CliAuthState::Unknown
                };
            status.note = err_text
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .map(str::to_owned);
        }
        Err(err) => {
            status.auth_state = CliAuthState::Unknown;
            status.note = Some(err.to_string());
        }
    }

    status
}

pub(crate) fn parse_agy_models(text: &str) -> Vec<CliModelEntry> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty()
                || line.starts_with("Fetching")
                || line.starts_with("Available")
                || line.starts_with("Listing")
            {
                return None;
            }
            let (id, label) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            let label = label.trim();
            if id.is_empty()
                || id == "default"
                || !id.chars().all(|c| {
                    c.is_ascii_alphanumeric()
                        || matches!(c, '-' | '_' | '.' | '[' | ']' | '=' | ',')
                })
            {
                return None;
            }
            Some(CliModelEntry {
                id: id.to_owned(),
                label: (!label.is_empty()).then(|| label.to_owned()),
            })
        })
        .collect()
}

pub(crate) async fn fetch_antigravity_quota(
    bin: &Path,
    home: &Path,
) -> Result<SubscriptionQuotaSnapshot> {
    let out = run_cli(bin, home, &["usage", "--json"], PROBE_TIMEOUT).await?;
    if !out.status.success() {
        let msg = first_non_empty_line(&out.stderr)
            .or_else(|| first_non_empty_line(&out.stdout))
            .unwrap_or_else(|| "Antigravity CLI usage check failed".to_owned());
        return Err(AppError::Provider(msg));
    }
    parse_agy_cli_usage(&out.stdout)
}

pub(crate) fn parse_agy_cli_usage(stdout: &[u8]) -> Result<SubscriptionQuotaSnapshot> {
    let payload = extract_json_object(stdout).ok_or_else(|| {
        AppError::Provider("Antigravity CLI returned unreadable usage JSON".into())
    })?;
    let groups = payload
        .pointer("/command/data/groups")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            AppError::Provider("Antigravity usage JSON did not include quota groups".into())
        })?;

    let mut windows = Vec::new();
    for group in groups {
        let raw_group = group
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("Models");
        let group_label = compact_agy_group_label(raw_group);
        let Some(buckets) = group.get("buckets").and_then(Value::as_array) else {
            continue;
        };

        let mut group_windows: Vec<(u8, QuotaWindow)> = Vec::new();
        for bucket in buckets {
            let Some(remaining) = bucket
                .get("remaining_fraction")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite())
            else {
                continue;
            };
            let used_percent = ((1.0 - remaining.clamp(0.0, 1.0)) * 100.0).clamp(0.0, 100.0);
            let raw_window = bucket.get("window").and_then(Value::as_str).unwrap_or("");
            let (order, mins, period) = match raw_window {
                "5h" => (0_u8, Some(300_i64), "5-hour"),
                "weekly" => (1_u8, Some(10080_i64), "Weekly"),
                other => (2_u8, None, if other.is_empty() { "Quota" } else { other }),
            };
            let id = bucket
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(|s| format!("agy.{s}"))
                .unwrap_or_else(|| format!("agy.{raw_window}"));
            let resets_at = bucket
                .get("reset_time")
                .and_then(Value::as_str)
                .and_then(format_non_epoch_rfc3339_utc);

            group_windows.push((
                order,
                QuotaWindow {
                    id,
                    label: format!("{group_label} · {period}"),
                    used_percent,
                    window_duration_mins: mins,
                    resets_at,
                },
            ));
        }
        group_windows.sort_by_key(|(order, _)| *order);
        windows.extend(group_windows.into_iter().map(|(_, win)| win));
    }

    Ok(SubscriptionQuotaSnapshot {
        plan_type: None,
        windows,
        credits: None,
    })
}

fn compact_agy_group_label(name: &str) -> &str {
    match name.trim().to_ascii_lowercase().as_str() {
        "gemini models" => "Gemini",
        "claude and gpt models" => "Claude & GPT",
        _ => name.trim(),
    }
}

// --- OpenCode ---

async fn probe_opencode(bin: Option<PathBuf>, home: &Path) -> CliProviderStatus {
    let mut status = base_status(
        "opencode",
        "OpenCode",
        "opencode",
        "opencode auth login",
        bin.as_deref(),
    );
    let Some(bin) = bin else {
        return status;
    };

    let (version, auth_out, models_out) = tokio::join!(
        probe_version(&bin, home),
        run_cli(&bin, home, &["auth", "list"], PROBE_TIMEOUT),
        run_cli(&bin, home, &["models"], PROBE_TIMEOUT),
    );
    status.version = version;

    let models = models_out
        .ok()
        .filter(|out| out.status.success())
        .map(|out| parse_opencode_models(&String::from_utf8_lossy(&out.stdout)))
        .unwrap_or_default();
    status.models = models;

    let auth_providers = auth_out
        .ok()
        .filter(|out| out.status.success())
        .map(|out| parse_opencode_auth_list(&String::from_utf8_lossy(&out.stdout)))
        .unwrap_or_default();

    if !auth_providers.is_empty() {
        status.auth_state = CliAuthState::Ready;
        status.auth_method = Some("oauth".to_owned());
        status.account = Some(auth_providers.join(", "));
    } else if !status.models.is_empty() {
        status.auth_state = CliAuthState::Ready;
        status.auth_method = Some("local".to_owned());
        status.note = Some(
            "Free models ready; run `opencode auth login` to connect paid providers.".to_owned(),
        );
    } else {
        status.auth_state = CliAuthState::NeedsLogin;
    }

    status
}

pub(crate) fn parse_opencode_models(text: &str) -> Vec<CliModelEntry> {
    let mut seen = HashSet::new();
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && line.contains('/') && !line.contains(' '))
        .filter(|line| seen.insert((*line).to_owned()))
        .map(|id| CliModelEntry {
            id: id.to_owned(),
            label: None,
        })
        .collect()
}

pub(crate) fn parse_opencode_auth_list(text: &str) -> Vec<String> {
    let mut providers = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if lower.contains("no authenticated")
            || lower.contains("not logged")
            || lower.starts_with("providers")
            || line.starts_with('─')
        {
            continue;
        }
        let token = line
            .split_whitespace()
            .next()
            .map(|t| t.trim_end_matches(':'))
            .unwrap_or("");
        if !token.is_empty() {
            providers.push(token.to_owned());
        }
    }
    providers
}

// --- Shared helpers ---

fn non_empty_str(val: &Value, key: &str) -> Option<String> {
    val.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn parse_number_value(raw: &Value) -> Option<f64> {
    let parsed = match raw {
        Value::Number(num) => num.as_f64(),
        Value::String(text) => text.trim().parse::<f64>().ok(),
        _ => None,
    }?;
    (parsed.is_finite() && parsed >= 0.0).then_some(parsed)
}

fn format_epoch_utc(timestamp: i64) -> Option<String> {
    DateTime::<Utc>::from_timestamp(timestamp, 0)
        .map(|dt| dt.to_rfc3339_opts(SecondsFormat::AutoSi, true))
}

fn format_rfc3339_utc(raw: &str) -> Option<String> {
    DateTime::parse_from_rfc3339(raw.trim()).ok().map(|dt| {
        dt.with_timezone(&Utc)
            .to_rfc3339_opts(SecondsFormat::AutoSi, true)
    })
}

fn format_non_epoch_rfc3339_utc(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let dt = DateTime::parse_from_rfc3339(trimmed).ok()?;
    if dt.timestamp() <= 0 {
        return None;
    }
    Some(
        dt.with_timezone(&Utc)
            .to_rfc3339_opts(SecondsFormat::AutoSi, true),
    )
}

fn duration_label(duration_mins: i64) -> String {
    if duration_mins % (24 * 60) == 0 {
        format!("{}-day", duration_mins / (24 * 60))
    } else if duration_mins % 60 == 0 {
        format!("{}-hour", duration_mins / 60)
    } else {
        format!("{duration_mins}-minute")
    }
}

/// Concurrent status check helper used when refreshing CLI subscription quotas.
pub(crate) async fn check_ready_for_quota(probe: &LocalCliProbe) -> (bool, bool, bool) {
    let (codex, claude, agy) = future::join3(
        async {
            match probe.locate_codex() {
                Some(bin) => {
                    match run_cli(&bin, &probe.home, &["login", "status"], PROBE_TIMEOUT).await {
                        Ok(out) => {
                            parse_codex_login_status(out.status.code(), &out.stdout, &out.stderr)
                                .auth_state
                                == CliAuthState::Ready
                        }
                        Err(_) => false,
                    }
                }
                None => false,
            }
        },
        async {
            match probe.locate_claude() {
                Some(bin) => match run_cli(
                    &bin,
                    &probe.home,
                    &["auth", "status", "--json"],
                    PROBE_TIMEOUT,
                )
                .await
                {
                    Ok(out) => {
                        parse_claude_auth_status(out.status.code(), &out.stdout, &out.stderr)
                            .auth_state
                            == CliAuthState::Ready
                    }
                    Err(_) => false,
                },
                None => false,
            }
        },
        async {
            match probe.locate_antigravity() {
                Some(bin) => match run_cli(&bin, &probe.home, &["models"], PROBE_TIMEOUT).await {
                    Ok(out) => {
                        out.status.success()
                            && !parse_agy_models(&String::from_utf8_lossy(&out.stdout)).is_empty()
                    }
                    Err(_) => false,
                },
                None => false,
            }
        },
    )
    .await;
    (codex, claude, agy)
}

pub(crate) fn cli_id_from_profile_id(profile_id: &str) -> Option<&str> {
    match profile_id {
        "cli:codex" => Some("codex"),
        "cli:claude" => Some("claude"),
        "cli:antigravity" => Some("antigravity"),
        "cli:opencode" => Some("opencode"),
        _ => None,
    }
}

pub(crate) fn virtual_cli_profile(status: &CliProviderStatus) -> Option<ProviderProfile> {
    let (id, name, provider_kind) = match status.id.as_str() {
        "codex" => ("cli:codex", "Codex CLI", Provider::OpenAI),
        "claude" => ("cli:claude", "Claude Code", Provider::Anthropic),
        "antigravity" => ("cli:antigravity", "Antigravity", Provider::Antigravity),
        "opencode" => ("cli:opencode", "OpenCode CLI", Provider::OpenCode),
        _ => return None,
    };
    Some(ProviderProfile {
        id: id.to_owned(),
        name: name.to_owned(),
        provider_kind,
        auth_method: AuthMethod::Cli,
        base_url: None,
    })
}

pub(crate) fn virtual_cli_profiles(
    statuses: &[CliProviderStatus],
    saved_profiles: &[ProviderProfile],
) -> Vec<ProviderProfile> {
    // A subscription already saved as an OAuth profile is offered once, not again as its CLI.
    let has_oauth = |kind: Provider| {
        saved_profiles
            .iter()
            .any(|p| p.provider_kind == kind && p.auth_method == AuthMethod::OAuth)
    };
    let (has_openai_oauth, has_anthropic_oauth) =
        (has_oauth(Provider::OpenAI), has_oauth(Provider::Anthropic));
    statuses
        .iter()
        .filter(|status| status.auth_state == CliAuthState::Ready)
        .filter(|status| !(status.id == "codex" && has_openai_oauth))
        .filter(|status| !(status.id == "claude" && has_anthropic_oauth))
        .filter_map(virtual_cli_profile)
        .collect()
}

pub(crate) fn cli_profile_models(
    statuses: &[CliProviderStatus],
    profile_id: &str,
) -> Option<(ProviderProfile, Vec<ModelInfo>)> {
    let cli_id = cli_id_from_profile_id(profile_id)?;
    let status = statuses.iter().find(|s| s.id == cli_id)?;
    cli_profile_models_for_status(status, cli_id)
}

fn cli_profile_models_for_status(
    status: &CliProviderStatus,
    cli_id: &str,
) -> Option<(ProviderProfile, Vec<ModelInfo>)> {
    let profile = virtual_cli_profile(status)?;
    let mut models: Vec<ModelInfo> = status
        .models
        .iter()
        .map(|entry| ModelInfo {
            id: entry.id.clone(),
            name: entry.label.clone(),
            description: None,
            context_window: context_window_for_model(&entry.id),
            is_reasoning: (cli_id == "codex" && is_choosable(&Provider::OpenAI, &entry.id))
                .then_some(true),
            openrouter: None,
            is_free: None,
            released_at: None,
        })
        .collect();
    if models.is_empty() && matches!(cli_id, "codex" | "claude") {
        models = get_static_models(profile.provider_kind.clone());
    }
    Some((profile, models))
}

fn backend_for_cli_id(cli_id: &str) -> Option<CliBackendKind> {
    match cli_id {
        "codex" => Some(CliBackendKind::Codex),
        "claude" => Some(CliBackendKind::Claude),
        "antigravity" => Some(CliBackendKind::Antigravity),
        "opencode" => Some(CliBackendKind::OpenCode),
        _ => None,
    }
}

fn default_model_for_cli(cli_id: &str, models: &[ModelInfo]) -> Option<String> {
    match cli_id {
        "codex" => {
            if models.is_empty() || models.iter().any(|m| m.id == DEFAULT_MAIN_MODEL) {
                Some(DEFAULT_MAIN_MODEL.to_owned())
            } else {
                models.first().map(|m| m.id.clone())
            }
        }
        "claude" => {
            if models.is_empty() || models.iter().any(|m| m.id == DEFAULT_ANTHROPIC_MODEL) {
                Some(DEFAULT_ANTHROPIC_MODEL.to_owned())
            } else {
                models.first().map(|m| m.id.clone())
            }
        }
        _ => models.first().map(|m| m.id.clone()),
    }
}

fn resolve_from_status(
    config: &AppConfig,
    probe: &LocalCliProbe,
    status: &CliProviderStatus,
    cli_id: &str,
    profile_id: &str,
    requested_model: Option<&str>,
) -> Result<crate::provider_runtime::ResolvedRuntimeProvider> {
    if !status.installed {
        return Err(AppError::Provider(format!(
            "{} CLI (`{}`) is not installed",
            status.name, status.binary
        )));
    }
    if status.auth_state != CliAuthState::Ready {
        return Err(AppError::Provider(format!(
            "{} CLI requires sign-in: run `{}`",
            status.name, status.login_command
        )));
    }
    let binary = status
        .path
        .as_deref()
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            AppError::Provider(format!("{} CLI binary path is unavailable", status.name))
        })?;
    let backend = backend_for_cli_id(cli_id)
        .ok_or_else(|| AppError::Provider(format!("Unsupported CLI backend '{cli_id}'")))?;

    let (_, catalog) = cli_profile_models_for_status(status, cli_id)
        .ok_or_else(|| AppError::Provider(format!("No model catalog for '{profile_id}'")))?;

    let effective_model = match requested_model.map(str::trim).filter(|m| !m.is_empty()) {
        Some(explicit) => {
            if !catalog.is_empty() && !catalog.iter().any(|m| m.id == explicit) {
                return Err(AppError::Validation(format!(
                    "Model '{explicit}' is unavailable for {profile_id}"
                )));
            }
            explicit.to_owned()
        }
        None => config
            .chat_model_for(profile_id)
            .filter(|id| cli_id != "codex" || catalog.iter().any(|m| m.id == *id))
            .map(str::to_owned)
            .or_else(|| default_model_for_cli(cli_id, &catalog))
            .ok_or_else(|| {
                AppError::Provider(format!(
                    "Set a model for {} first (no default model was returned by the CLI)",
                    status.name
                ))
            })?,
    };

    Ok(crate::provider_runtime::ResolvedRuntimeProvider {
        profile_id: profile_id.to_owned(),
        provider_kind: backend.provider_kind(),
        provider_config: ProviderConfig::CliHeadless {
            backend,
            binary,
            home: probe.home.clone(),
            model: effective_model,
        },
    })
}

pub(crate) async fn resolve_cli_provider(
    config: &AppConfig,
    cache: Option<&CliProvidersCache>,
    profile_id: &str,
    model: Option<&str>,
) -> Result<crate::provider_runtime::ResolvedRuntimeProvider> {
    let cli_id = cli_id_from_profile_id(profile_id)
        .ok_or_else(|| AppError::Provider(format!("Unknown CLI provider '{profile_id}'")))?;
    let probe = LocalCliProbe::for_model_selection(&config.local_clis);
    let status = match cache {
        Some(cache) => cache.cached_or_probe_one(&probe, cli_id).await,
        None => detect_provider(&probe, cli_id).await,
    }
    .ok_or_else(|| AppError::Provider(format!("CLI provider '{profile_id}' was not detected")))?;
    resolve_from_status(config, &probe, &status, cli_id, profile_id, model)
}

/// Resolve Dreaming against the selected CLI account and its catalog.
pub(crate) async fn resolve_available_cli_model(
    config: &AppConfig,
    cache: Option<&CliProvidersCache>,
    profile_id: &str,
    preferred: Option<&str>,
    implicit: bool,
) -> Result<crate::provider_runtime::ResolvedRuntimeProvider> {
    let cli_id = cli_id_from_profile_id(profile_id)
        .ok_or_else(|| AppError::Provider(format!("Unknown CLI provider '{profile_id}'")))?;
    let probe = LocalCliProbe::for_model_selection(&config.local_clis);
    let mut status = match cache {
        Some(cache) => cache.cached_or_probe_one(&probe, cli_id).await,
        None => detect_provider(&probe, cli_id).await,
    }
    .ok_or_else(|| AppError::Provider(format!("CLI provider '{profile_id}' was not detected")))?;
    if implicit && status.auth_method.as_deref() != Some("oauth") {
        return Err(AppError::Provider(format!(
            "'{profile_id}' is not a signed-in subscription"
        )));
    }
    if cli_id == "claude" && status.installed && status.auth_state == CliAuthState::Ready {
        let bin = status.path.as_deref().map(PathBuf::from).ok_or_else(|| {
            AppError::Provider("Claude Code CLI binary path is unavailable".into())
        })?;
        status.models = match cache {
            Some(cache) => cache.claude_supported_models(&probe, &bin).await?,
            None => fetch_claude_models(&bin, &probe.home).await?,
        };
    }
    resolve_available_from_status(config, &probe, &status, cli_id, profile_id, preferred)
}

fn resolve_available_from_status(
    config: &AppConfig,
    probe: &LocalCliProbe,
    status: &CliProviderStatus,
    cli_id: &str,
    profile_id: &str,
    preferred: Option<&str>,
) -> Result<crate::provider_runtime::ResolvedRuntimeProvider> {
    let (_, mut catalog) = cli_profile_models_for_status(status, cli_id)
        .ok_or_else(|| AppError::Provider(format!("No model catalog for '{profile_id}'")))?;
    // Empty live model metadata is not evidence that a bundled model is available.
    if matches!(cli_id, "codex" | "claude") && status.models.is_empty() {
        catalog.clear();
    }
    let listed = |id: &str| catalog.iter().any(|entry| entry.id == id);
    let preferred = preferred.map(str::trim).filter(|id| !id.is_empty());
    let model = preferred
        .filter(|id| listed(id))
        .map(str::to_owned)
        .or_else(|| {
            // OpenCode can route through arbitrary providers, so do not select a new route for it.
            (matches!(cli_id, "codex" | "claude" | "antigravity")
                && status.auth_method.as_deref() == Some("oauth"))
            .then(|| {
                config
                    .chat_model_for(profile_id)
                    .filter(|id| listed(id))
                    .map(str::to_owned)
                    .or_else(|| {
                        if cli_id == "claude" && !status.models.is_empty() {
                            catalog.first().map(|entry| entry.id.clone())
                        } else {
                            default_model_for_cli(cli_id, &catalog).filter(|id| listed(id))
                        }
                    })
            })
            .flatten()
        })
        .ok_or_else(|| {
            AppError::Provider(format!("No available dream model for '{profile_id}'"))
        })?;
    resolve_from_status(config, probe, status, cli_id, profile_id, Some(&model))
}

#[cfg(test)]
#[path = "cli_providers_tests.rs"]
mod tests;
