use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::{AutoCompactionConfig, ProviderProfile};
use crate::init;

pub const DEFAULT_OPENAI_MODEL: &str = "gpt-6.3-astra";

/// Security settings for the SSRF allowlist and reverse-proxy rate limiting.
/// Retired keys (`allowed_origins`, `permission_policy`, `sandbox`, `tls_mode`, `tls_cert`,
/// `tls_key`) in older configs are ignored on load; a certificate of your own now goes in
/// `[remote]`.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SecurityConfig {
    /// SSRF: hosts explicitly allowed even if their IPs are in private ranges.
    pub allowed_external_hosts: Vec<String>,
    /// CIDR ranges of trusted reverse proxies whose X-Forwarded-For header is
    /// honored for rate limiting. Empty list (default) means X-Forwarded-For
    /// is never trusted — the raw TCP peer address is always used.
    #[serde(default)]
    pub trusted_proxies: Vec<String>,
}

/// How other computers reach the server (docs/features/operations.md, *Remote port*). The API
/// port (`host`:`port`) stays on this computer; the remote port takes only requests signed by a
/// registered desktop's own key, and connect codes that register one.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum RemoteMode {
    /// No remote port: desktops reach the server on its own computer or over Tailscale Serve.
    #[default]
    Off,
    /// Plain HTTP behind an HTTPS proxy that is the only way in (a platform's edge such as
    /// Railway's, Caddy, a Cloudflare Tunnel); the client address comes from the proxy's
    /// `X-Real-IP` or `X-Forwarded-For`.
    Edge,
    /// The server serves HTTPS itself, with `tls_cert`/`tls_key` or with a certificate it makes
    /// once and desktops pin through their connect code.
    Tls,
}

impl RemoteMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Edge => "edge",
            Self::Tls => "tls",
        }
    }
}

/// Media object storage backend.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum StorageBackend {
    #[default]
    Local,
    S3,
}

fn default_storage_region() -> String {
    "auto".to_owned()
}

fn default_storage_prefix() -> String {
    "media".to_owned()
}

/// Media object storage (`[storage]` in `config.toml` or `RUSHDINO_STORAGE__*` env vars).
/// Supports Railway Buckets, Cloudflare R2, AWS S3, GCS (S3 interop), and MinIO.
/// Credentials are read from environment variables and never persisted to `config.toml`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct StorageConfig {
    pub backend: StorageBackend,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bucket: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    #[serde(default = "default_storage_region")]
    pub region: String,
    #[serde(default = "default_storage_prefix")]
    pub prefix: String,
    /// Force path-style S3 URLs (`endpoint/bucket/key`). `None` defaults to `true` when a
    /// custom `endpoint` is set (Railway Bucket, R2, MinIO, GCS) and `false` for AWS S3.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path_style: Option<bool>,
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            backend: StorageBackend::Local,
            bucket: None,
            endpoint: None,
            region: default_storage_region(),
            prefix: default_storage_prefix(),
            path_style: None,
        }
    }
}

/// The remote port. Containers set it through the environment
/// (`RUSHDINO_REMOTE__MODE`, `RUSHDINO_REMOTE__PORT`, `RUSHDINO_REMOTE__PUBLIC_URL`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct RemoteConfig {
    pub mode: RemoteMode,
    pub host: String,
    pub port: u16,
    /// The address desktops connect to, written into connect codes. Unset, `tls` guesses this
    /// computer's address and `edge` leaves it out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub public_url: Option<String>,
    /// A certificate chain of your own for `tls` (PEM), such as one from Let's Encrypt. Without
    /// it the server makes its own under `<home>/tls/`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tls_cert: Option<PathBuf>,
    /// The private key of `tls_cert` (PEM).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tls_key: Option<PathBuf>,
}

/// The remote port's default: next to the API's 28847.
pub const DEFAULT_REMOTE_PORT: u16 = 28843;

impl Default for RemoteConfig {
    fn default() -> Self {
        Self {
            mode: RemoteMode::Off,
            host: "0.0.0.0".to_owned(),
            port: DEFAULT_REMOTE_PORT,
            public_url: None,
            tls_cert: None,
            tls_key: None,
        }
    }
}

/// Agent runtime settings (e.g. context window size). Retired keys (`tool_scope`,
/// `tool_selection`, `model_selection`, `model_routing`) in an older config are ignored.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentSection {
    /// Enable Jev for tool-call metrics. Dreaming automatically uses connected evaluators.
    #[serde(default)]
    pub jev: bool,
    #[serde(default)]
    pub tool_evaluation: bool,
    #[serde(default)]
    pub thinking_level: Option<String>,
    /// Upper bound on the context budget. A model whose catalog window is smaller uses its window. Defaults to 272,000.
    pub max_context_tokens: Option<usize>,
    /// Maximum number of react-loop iterations per run. Defaults to 100.
    /// Increase this for long-running tasks that require many tool calls.
    pub max_iterations: Option<usize>,
    /// When Dino starts tool work without saying so, write a one-line reply
    /// first so the user hears back at once.
    #[serde(default = "default_acknowledge_tool_work")]
    pub acknowledge_tool_work: bool,
    /// Server-owned recovery: wake Main in one bounded recovery turn when a run hits a
    /// recoverable failure, and escalate teammate failures to Main. Defaults to true.
    #[serde(default = "default_auto_recovery")]
    pub auto_recovery: bool,
}

fn default_acknowledge_tool_work() -> bool {
    true
}

fn default_auto_recovery() -> bool {
    true
}

impl Default for AgentSection {
    fn default() -> Self {
        Self {
            jev: false,
            tool_evaluation: false,
            thinking_level: None,
            max_context_tokens: None,
            max_iterations: None,
            acknowledge_tool_work: true,
            auto_recovery: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct McpServerConfig {
    pub name: String,
    pub url: String,
    pub auth_header: Option<String>,
    /// The operator signs in to this server with OAuth; the grant lives in `credentials.toml`
    /// under `mcp_oauth.<name>`, never here.
    #[serde(default, skip_serializing_if = "is_false")]
    pub oauth: bool,
    /// Scopes asked for at sign-in; empty asks for what the server advertises.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scopes: Vec<String>,
    /// Reached as the GitHub account already signed in on the server's machine (the GitHub
    /// CLI's), so no sign-in or OAuth client is kept here.
    #[serde(default, skip_serializing_if = "is_false")]
    pub github_account: bool,
}

impl McpServerConfig {
    /// Whether the connection settings are unchanged.
    pub fn same_connection(&self, other: &Self) -> bool {
        self.name == other.name
            && self.url == other.url
            && self.auth_header == other.auth_header
            && self.oauth == other.oauth
            && self.scopes == other.scopes
            && self.github_account == other.github_account
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Local span store and trace API settings (P1-A1).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct TracingConfig {
    pub enabled: bool,
    pub max_excerpt_bytes: usize,
    pub channel_capacity: usize,
    /// Days to keep detailed spans before rollup deletes them.
    pub retention_days: u32,
}

impl Default for TracingConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_excerpt_bytes: 4096,
            channel_capacity: 1024,
            retention_days: 30,
        }
    }
}

/// Where to find the local CLIs RushDino drives as backends (Codex, Antigravity, Claude, OpenCode).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocalClisConfig {
    /// Searched before `PATH` and the usual install directories.
    #[serde(default)]
    pub bin_dirs: Vec<PathBuf>,
    /// The user home the CLIs run under: their sign-in files and home bin dirs, and the home
    /// whose hidden folders a shell may not write. Default the user's home.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<PathBuf>,
    /// Also search `PATH` and standard system/home install directories (default `true`).
    #[serde(default = "default_true")]
    pub discover_system_paths: bool,
}

fn default_true() -> bool {
    true
}

impl Default for LocalClisConfig {
    fn default() -> Self {
        Self {
            bin_dirs: Vec::new(),
            home: None,
            discover_system_paths: true,
        }
    }
}

/// Which browser the `browser` tool drives. The default is `chrome` on macOS and Windows and
/// `headless` on Linux, where RushDino runs as a server with no desktop Chrome to attach to.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum BrowserMode {
    /// The operator's own running Chrome (144 or newer, with remote debugging turned on at
    /// `chrome://inspect/#remote-debugging`): no second browser, each bot works in its own tab.
    Chrome,
    /// A separate headless browser, for a server with no desktop Chrome to attach to.
    Headless,
}

impl Default for BrowserMode {
    fn default() -> Self {
        if cfg!(target_os = "linux") {
            Self::Headless
        } else {
            Self::Chrome
        }
    }
}

/// The `browser` tool: bots drive a browser through agent-browser, one tab per bot.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct BrowserConfig {
    /// Bots may use the browser (default `true`).
    pub enabled: bool,
    pub mode: BrowserMode,
    /// In `chrome` mode, attach to this DevTools endpoint (a port such as `9222`, or a URL)
    /// instead of finding the running Chrome.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cdp: Option<String>,
    /// A bot's tab closes after this many minutes unused (default 10).
    pub idle_minutes: u32,
    /// Run this agent-browser binary instead of the pinned copy RushDino downloads.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binary: Option<PathBuf>,
}

impl Default for BrowserConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: BrowserMode::default(),
            cdp: None,
            idle_minutes: 10,
            binary: None,
        }
    }
}

/// Failure limits and loop guards for autonomous work.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct LimitsConfig {
    /// Consecutive failed runs after which an Agent is paused.
    #[serde(default = "default_consecutive_failures_before_pause")]
    pub consecutive_failures_before_pause: u32,
    /// Identical tool calls in a row that stop a turn as `loop_stall`.
    pub repeated_tool_calls: usize,
    /// Optional soft/hard daily spend cap in USD across LLM and metered service usage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily_budget_usd: Option<f64>,
    /// Optional soft/hard rolling 7-day spend cap in USD across LLM and metered service usage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weekly_budget_usd: Option<f64>,
    /// When true, exceeding a configured budget logs an alert instead of blocking runs.
    #[serde(default)]
    pub allow_over_budget: bool,
    /// Maximum concurrent teammate inbox workers (1..=16).
    #[serde(default = "default_max_concurrent_inbox_workers")]
    pub max_concurrent_inbox_workers: usize,
    /// Maximum concurrent isolated Board follow-up checks (1..=8).
    #[serde(default = "default_max_concurrent_follow_ups")]
    pub max_concurrent_follow_ups: usize,
    /// Maximum concurrent async subagents (`fresh` and `fork`) across all conversations (1..=16).
    #[serde(default = "default_max_concurrent_subagents")]
    pub max_concurrent_subagents: usize,
    /// Maximum enabled recurring routines / goals across all bots (1..=100).
    #[serde(default = "default_max_active_routines")]
    pub max_active_routines: usize,
    /// Maximum pending one-shot check-ins across all bots (1..=50).
    #[serde(default = "default_max_active_one_shots")]
    pub max_active_one_shots: usize,
}

fn default_consecutive_failures_before_pause() -> u32 {
    6
}

fn default_max_concurrent_inbox_workers() -> usize {
    4
}

fn default_max_concurrent_follow_ups() -> usize {
    2
}

fn default_max_concurrent_subagents() -> usize {
    4
}

fn default_max_active_routines() -> usize {
    20
}

fn default_max_active_one_shots() -> usize {
    10
}

impl LimitsConfig {
    pub fn validate(&self) -> crate::Result<()> {
        for (label, value) in [
            ("limits.daily_budget_usd", self.daily_budget_usd),
            ("limits.weekly_budget_usd", self.weekly_budget_usd),
        ] {
            if let Some(budget) = value {
                if !budget.is_finite() || budget <= 0.0 {
                    return Err(crate::AppError::Validation(format!(
                        "{label} must be a positive finite USD amount"
                    )));
                }
            }
        }
        for (label, value, min, max) in [
            (
                "limits.max_concurrent_inbox_workers",
                self.max_concurrent_inbox_workers,
                1,
                16,
            ),
            (
                "limits.max_concurrent_follow_ups",
                self.max_concurrent_follow_ups,
                1,
                8,
            ),
            (
                "limits.max_concurrent_subagents",
                self.max_concurrent_subagents,
                1,
                16,
            ),
            (
                "limits.max_active_routines",
                self.max_active_routines,
                1,
                100,
            ),
            (
                "limits.max_active_one_shots",
                self.max_active_one_shots,
                1,
                50,
            ),
        ] {
            if !(min..=max).contains(&value) {
                return Err(crate::AppError::Validation(format!(
                    "{label} must be between {min} and {max}"
                )));
            }
        }
        Ok(())
    }
}

impl Default for LimitsConfig {
    fn default() -> Self {
        Self {
            consecutive_failures_before_pause: default_consecutive_failures_before_pause(),
            repeated_tool_calls: 3,
            daily_budget_usd: None,
            weekly_budget_usd: None,
            allow_over_budget: false,
            max_concurrent_inbox_workers: default_max_concurrent_inbox_workers(),
            max_concurrent_follow_ups: default_max_concurrent_follow_ups(),
            max_concurrent_subagents: default_max_concurrent_subagents(),
            max_active_routines: default_max_active_routines(),
            max_active_one_shots: default_max_active_one_shots(),
        }
    }
}

/// Zero-distraction notification policy enforced by `AttentionGuard` on proactive deliveries
/// (routines, goals, and Board follow-ups). Never gates direct chat answers, input requests,
/// or `needs_you` escalations.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct NotificationPolicyConfig {
    /// Quiet-hours start in 24h `HH:MM` format (paired with `quiet_hours_end`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quiet_hours_start: Option<String>,
    /// Quiet-hours end in 24h `HH:MM` format (paired with `quiet_hours_start`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quiet_hours_end: Option<String>,
    /// Optional IANA timezone (or `"UTC"` / `"local"`). Defaults to UTC.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    /// Maximum proactive deliveries per destination per rolling hour (1..=60).
    #[serde(default = "default_max_proactive_per_hour")]
    pub max_proactive_per_hour: u32,
    /// Suppress identical proactive messages within this window in seconds (60..=86400).
    #[serde(default = "default_dedup_window_secs")]
    pub dedup_window_secs: u64,
    /// When true, defer proactive deliveries during quiet hours into a single end-of-window
    /// digest; when false, suppress them.
    #[serde(default = "default_batch_digest_during_quiet_hours")]
    pub batch_digest_during_quiet_hours: bool,
}

fn default_max_proactive_per_hour() -> u32 {
    6
}

fn default_dedup_window_secs() -> u64 {
    3600
}

fn default_batch_digest_during_quiet_hours() -> bool {
    true
}

/// Parses a strict 24-hour `"HH:MM"` string.
pub fn parse_hhmm(raw: &str) -> Option<(u32, u32)> {
    let trimmed = raw.trim();
    if trimmed.len() != 5 || trimmed.as_bytes()[2] != b':' {
        return None;
    }
    let hour: u32 = trimmed[..2].parse().ok()?;
    let min: u32 = trimmed[3..].parse().ok()?;
    if hour < 24 && min < 60 {
        Some((hour, min))
    } else {
        None
    }
}

impl NotificationPolicyConfig {
    pub fn validate(&self) -> crate::Result<()> {
        let start = self
            .quiet_hours_start
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let end = self
            .quiet_hours_end
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        match (start, end) {
            (None, None) => {}
            (Some(s), Some(e)) => {
                let parsed_start = parse_hhmm(s).ok_or_else(|| {
                    crate::AppError::Validation(
                        "notifications.quiet_hours_start must use 24h HH:MM format".to_owned(),
                    )
                })?;
                let parsed_end = parse_hhmm(e).ok_or_else(|| {
                    crate::AppError::Validation(
                        "notifications.quiet_hours_end must use 24h HH:MM format".to_owned(),
                    )
                })?;
                if parsed_start == parsed_end {
                    return Err(crate::AppError::Validation(
                        "notifications quiet hours start and end must differ".to_owned(),
                    ));
                }
            }
            _ => {
                return Err(crate::AppError::Validation(
                    "notifications.quiet_hours_start and quiet_hours_end must both be set or both omitted".to_owned(),
                ));
            }
        }
        if !(1..=60).contains(&self.max_proactive_per_hour) {
            return Err(crate::AppError::Validation(
                "notifications.max_proactive_per_hour must be between 1 and 60".to_owned(),
            ));
        }
        if !(60..=86_400).contains(&self.dedup_window_secs) {
            return Err(crate::AppError::Validation(
                "notifications.dedup_window_secs must be between 60 and 86400".to_owned(),
            ));
        }
        Ok(())
    }
}

impl Default for NotificationPolicyConfig {
    fn default() -> Self {
        Self {
            quiet_hours_start: None,
            quiet_hours_end: None,
            timezone: None,
            max_proactive_per_hour: default_max_proactive_per_hour(),
            dedup_window_secs: default_dedup_window_secs(),
            batch_digest_during_quiet_hours: default_batch_digest_during_quiet_hours(),
        }
    }
}

/// Installed skills and tools left out of the live configuration.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct CapabilitiesConfig {
    pub disabled_skills: Vec<String>,
    pub disabled_tools: Vec<String>,
}

/// Fractions of the context window: compaction starts above `threshold`
/// and keeps the most recent `keep_recent` verbatim.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CompactionConfig {
    pub threshold: f64,
    pub keep_recent: f64,
}

impl Default for CompactionConfig {
    fn default() -> Self {
        Self {
            threshold: 0.85,
            keep_recent: 0.40,
        }
    }
}

/// Prompt settings.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PromptConfig {
    /// Characters of pinned-instruction text one context receives; whole pins, newest first.
    #[serde(
        default = "default_pinned_instructions_max_chars",
        deserialize_with = "deserialize_pinned_instructions_max_chars"
    )]
    pub pinned_instructions_max_chars: usize,
}

impl Default for PromptConfig {
    fn default() -> Self {
        Self {
            pinned_instructions_max_chars: default_pinned_instructions_max_chars(),
        }
    }
}

fn default_pinned_instructions_max_chars() -> usize {
    2000
}

fn deserialize_pinned_instructions_max_chars<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<usize, D::Error> {
    let chars = usize::deserialize(deserializer)?;
    if !(1..=20_000).contains(&chars) {
        return Err(serde::de::Error::custom(
            "pinned_instructions_max_chars must be between 1 and 20000",
        ));
    }
    Ok(chars)
}

/// When dreams run and how much one may do (ADR 0035). Dreams run once a day: in the local
/// overnight window `[window_start_hour, window_end_hour)`, or, when that window was missed,
/// at the next time the server has been idle for `idle_minutes`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct DreamingConfig {
    /// Whether dreams start on their own; the operator can always start one.
    pub scheduled: bool,
    #[serde(deserialize_with = "deserialize_hour")]
    pub window_start_hour: u32,
    #[serde(deserialize_with = "deserialize_hour")]
    pub window_end_hour: u32,
    pub idle_minutes: u32,
    /// Operations one dream may propose; the rest waits for the next dream.
    pub max_operations: usize,
    /// Model tokens one dream may spend; what is left resumes from the checkpoint.
    pub token_budget: u64,
    /// Opportunities below which a Guidance item's verdict is "insufficient data" and it stays.
    pub min_opportunities: u32,
    /// Compliance, in percent of opportunities, below which an item retires once it has the
    /// minimum opportunities.
    pub low_compliance_percent: u32,
    /// Harmed complied opportunities that revert an item.
    pub harm_to_revert: u32,
    /// Days after admission during which an item counts as newly admitted, so harm on a turn
    /// can be attributed to it.
    pub observation_window_days: u32,
    /// Characters all active Guidance may use in a prompt; past it the items with the weakest
    /// evidence retire first.
    pub guidance_budget_chars: usize,
    /// Minutes a bot must stay idle before staged Dreaming changes commit silently
    /// so hot prompt caches are not invalidated (0 commits immediately when not running).
    pub idle_commit_cooldown_minutes: u32,
    /// Enables bounded gap-driven quarantined web research during background dreams.
    pub web_research_enabled: bool,
    /// Maximum number of Learning Agenda items researched in a single dream.
    pub max_research_per_dream: usize,
    /// Minimum labeled turns before the calibration circuit breaker can trip.
    pub calibration_min_labeled: i64,
    /// Minimum opportunity/compliance agreement percentage (0-100) before pausing new Guidance.
    pub calibration_min_agreement_percent: u32,
}

impl Default for DreamingConfig {
    fn default() -> Self {
        Self {
            scheduled: true,
            window_start_hour: 2,
            window_end_hour: 6,
            idle_minutes: 30,
            max_operations: 10,
            token_budget: 50_000,
            min_opportunities: 5,
            low_compliance_percent: 30,
            harm_to_revert: 2,
            observation_window_days: 14,
            guidance_budget_chars: 2_000,
            idle_commit_cooldown_minutes: 15,
            web_research_enabled: false,
            max_research_per_dream: 2,
            calibration_min_labeled: 5,
            calibration_min_agreement_percent: 80,
        }
    }
}

fn deserialize_hour<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<u32, D::Error> {
    let hour = u32::deserialize(deserializer)?;
    if hour > 23 {
        return Err(serde::de::Error::custom("an hour must be between 0 and 23"));
    }
    Ok(hour)
}

/// Main chat's saved picker choice: the only model a profile runs when a run names none.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ChatModelChoice {
    pub profile_id: String,
    pub model: String,
}

/// A saved choice as older configs wrote it, with no model while it followed the profile's
/// default model; [`AppConfig::load_from_path`] fills that model in.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedChatModelChoice {
    profile_id: String,
    #[serde(default)]
    model: Option<String>,
}

fn complete_chat_model_choice<'de, D>(deserializer: D) -> Result<Option<ChatModelChoice>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let saved = Option::<SavedChatModelChoice>::deserialize(deserializer)?;
    Ok(saved.and_then(|saved| {
        let model = saved.model?.trim().to_owned();
        (!model.is_empty()).then_some(ChatModelChoice {
            profile_id: saved.profile_id,
            model,
        })
    }))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub host: String,
    pub port: u16,
    pub log_level: String,
    pub profiles: Vec<ProviderProfile>,
    #[serde(default, deserialize_with = "complete_chat_model_choice")]
    pub chat_model_choice: Option<ChatModelChoice>,
    pub data_dir: PathBuf,
    pub db_path: PathBuf,
    #[serde(default = "default_tinyfish_search_endpoint")]
    pub tinyfish_search_endpoint: String,
    /// models.dev catalog that says which wire API each OpenCode model speaks.
    #[serde(default = "default_opencode_metadata_url")]
    pub opencode_metadata_url: String,
    pub security: SecurityConfig,
    #[serde(default)]
    pub remote: RemoteConfig,
    #[serde(default)]
    pub storage: StorageConfig,
    #[serde(default)]
    pub agent: AgentSection,
    /// External MCP servers connected via HTTP/SSE.
    /// Tools discovered from these servers are available to all agents automatically.
    #[serde(default)]
    pub mcp_servers: Vec<McpServerConfig>,
    /// An older `[coding_agents]` section is read as this one (ADR 0056).
    #[serde(default)]
    pub local_clis: LocalClisConfig,
    #[serde(default)]
    pub browser: BrowserConfig,
    #[serde(default)]
    pub tracing: TracingConfig,
    #[serde(default)]
    pub limits: LimitsConfig,
    #[serde(default)]
    pub notifications: NotificationPolicyConfig,
    #[serde(default)]
    pub prompt: PromptConfig,
    #[serde(default)]
    pub dreaming: DreamingConfig,
    #[serde(default)]
    pub capabilities: CapabilitiesConfig,
    #[serde(default)]
    pub compaction: CompactionConfig,
    #[serde(default)]
    pub auto_compaction: AutoCompactionConfig,
}

fn default_tinyfish_search_endpoint() -> String {
    "https://api.search.tinyfish.ai".to_owned()
}

fn default_opencode_metadata_url() -> String {
    "https://models.dev/api.json".to_owned()
}

impl Default for AppConfig {
    fn default() -> Self {
        let home = init::default_home_dir();
        Self {
            host: "127.0.0.1".to_owned(),
            port: 28847,
            log_level: "info".to_owned(),
            profiles: Vec::new(),
            chat_model_choice: None,
            db_path: home.join("data.db"),
            data_dir: home,
            tinyfish_search_endpoint: default_tinyfish_search_endpoint(),
            opencode_metadata_url: default_opencode_metadata_url(),
            security: SecurityConfig::default(),
            remote: RemoteConfig::default(),
            storage: StorageConfig::default(),
            agent: AgentSection::default(),
            mcp_servers: Vec::new(),
            local_clis: LocalClisConfig::default(),
            browser: BrowserConfig::default(),
            tracing: TracingConfig::default(),
            limits: LimitsConfig::default(),
            notifications: NotificationPolicyConfig::default(),
            prompt: PromptConfig::default(),
            dreaming: DreamingConfig::default(),
            capabilities: CapabilitiesConfig::default(),
            compaction: CompactionConfig::default(),
            auto_compaction: AutoCompactionConfig::default(),
        }
    }
}

impl AppConfig {
    /// The model Main chat's picker saved for `profile_id`, used when a run names no model.
    pub fn chat_model_for(&self, profile_id: &str) -> Option<&str> {
        self.chat_model_choice
            .as_ref()
            .filter(|choice| choice.profile_id == profile_id)
            .map(|choice| choice.model.trim())
            .filter(|model| !model.is_empty())
    }
}

#[cfg(test)]
mod runtime_limits_tests {
    use super::*;

    #[test]
    fn limits_config_validates_bounds() {
        assert!(LimitsConfig::default().validate().is_ok());

        let mut bad = LimitsConfig {
            max_concurrent_inbox_workers: 0,
            ..Default::default()
        };
        assert!(bad.validate().is_err());

        bad.max_concurrent_inbox_workers = 4;
        bad.max_concurrent_follow_ups = 9;
        assert!(bad.validate().is_err());

        bad.max_concurrent_follow_ups = 2;
        bad.max_active_routines = 101;
        assert!(bad.validate().is_err());

        bad.max_active_routines = 20;
        bad.max_active_one_shots = 0;
        assert!(bad.validate().is_err());

        bad.max_active_one_shots = 10;
        bad.max_concurrent_subagents = 0;
        assert!(bad.validate().is_err());
        bad.max_concurrent_subagents = 17;
        assert!(bad.validate().is_err());
        bad.max_concurrent_subagents = 4;
        assert!(bad.validate().is_ok());
    }

    #[test]
    fn notification_policy_validates_hhmm_and_bounds() {
        assert!(NotificationPolicyConfig::default().validate().is_ok());
        assert_eq!(parse_hhmm("22:30"), Some((22, 30)));
        assert_eq!(parse_hhmm("24:00"), None);
        assert_eq!(parse_hhmm("9:00"), None);

        let mut p = NotificationPolicyConfig {
            quiet_hours_start: Some("22:00".into()),
            quiet_hours_end: None,
            ..Default::default()
        };
        assert!(p.validate().is_err());

        p.quiet_hours_end = Some("08:00".into());
        assert!(p.validate().is_ok());

        p.max_proactive_per_hour = 0;
        assert!(p.validate().is_err());

        p.max_proactive_per_hour = 6;
        p.dedup_window_secs = 30;
        assert!(p.validate().is_err());
    }
}
