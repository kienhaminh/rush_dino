use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::{AutoCompactionConfig, ProviderModelConfig, ProviderProfile};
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
}

fn default_consecutive_failures_before_pause() -> u32 {
    6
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

/// Prompt Epoch settings.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PromptConfig {
    #[serde(default, deserialize_with = "deserialize_epoch_retention_days")]
    pub epoch_retention_days: u32,
    /// Characters of pinned-instruction text one context receives; whole pins, newest first.
    #[serde(
        default = "default_pinned_instructions_max_chars",
        deserialize_with = "deserialize_pinned_instructions_max_chars"
    )]
    pub pinned_instructions_max_chars: usize,
    /// Minutes without operator conversation activity before idle maintenance may rebind pending
    /// Epochs (ADR context: pending boundaries).
    #[serde(
        default = "default_pending_epoch_idle_minutes",
        deserialize_with = "deserialize_pending_epoch_idle_minutes"
    )]
    pub pending_epoch_idle_minutes: u32,
}

impl Default for PromptConfig {
    fn default() -> Self {
        Self {
            epoch_retention_days: 0,
            pinned_instructions_max_chars: default_pinned_instructions_max_chars(),
            pending_epoch_idle_minutes: default_pending_epoch_idle_minutes(),
        }
    }
}

fn default_pending_epoch_idle_minutes() -> u32 {
    5
}

fn deserialize_pending_epoch_idle_minutes<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<u32, D::Error> {
    let minutes = u32::deserialize(deserializer)?;
    if !(0..=10_080).contains(&minutes) {
        return Err(serde::de::Error::custom(
            "pending_epoch_idle_minutes must be between 0 and 10080",
        ));
    }
    Ok(minutes)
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

fn deserialize_epoch_retention_days<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<u32, D::Error> {
    let days = u32::deserialize(deserializer)?;
    if days > 36_500 {
        return Err(serde::de::Error::custom(
            "epoch_retention_days must be between 0 and 36500",
        ));
    }
    Ok(days)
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
    pub fallback_profile_ids: Vec<String>,
    pub data_dir: PathBuf,
    pub db_path: PathBuf,
    #[serde(default = "default_tinyfish_search_endpoint")]
    pub tinyfish_search_endpoint: String,
    /// models.dev catalog that says which wire API each OpenCode model speaks.
    #[serde(default = "default_opencode_metadata_url")]
    pub opencode_metadata_url: String,
    pub openai: ProviderModelConfig,
    pub anthropic: ProviderModelConfig,
    pub security: SecurityConfig,
    #[serde(default)]
    pub remote: RemoteConfig,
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
            fallback_profile_ids: Vec::new(),
            db_path: home.join("data.db"),
            data_dir: home,
            tinyfish_search_endpoint: default_tinyfish_search_endpoint(),
            opencode_metadata_url: default_opencode_metadata_url(),
            openai: ProviderModelConfig {
                model: DEFAULT_OPENAI_MODEL.to_owned(),
            },
            anthropic: ProviderModelConfig {
                model: "claude-opus-5-5".to_owned(),
            },
            security: SecurityConfig::default(),
            remote: RemoteConfig::default(),
            agent: AgentSection::default(),
            mcp_servers: Vec::new(),
            local_clis: LocalClisConfig::default(),
            browser: BrowserConfig::default(),
            tracing: TracingConfig::default(),
            limits: LimitsConfig::default(),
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
