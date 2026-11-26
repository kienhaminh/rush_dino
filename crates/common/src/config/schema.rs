use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::{AutoCompactionConfig, ProviderModelConfig, ProviderProfile};
use crate::init;

// ---------------------------------------------------------------------------
// TLS / security configuration
// ---------------------------------------------------------------------------

/// TLS termination mode for the HTTP server.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum TlsMode {
    /// No TLS — plain HTTP.  Use this when TLS is terminated upstream (Nginx/Caddy).
    #[default]
    Proxy,
    /// Native TLS — `axum-server` binds HTTPS directly using the cert/key paths below.
    Native,
}

/// Operator-selected permission policy for agent execution.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PermissionPolicy {
    #[default]
    Standard,
    AutoReview,
    FullAccess,
}

/// Security-related settings for the HTTP server.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecurityConfig {
    #[serde(default)]
    pub permission_policy: PermissionPolicy,
    /// TLS mode: `"proxy"` (default) or `"native"`.
    pub tls_mode: TlsMode,
    /// Path to the TLS certificate file (PEM).  Required when `tls_mode = "native"`.
    pub tls_cert: Option<PathBuf>,
    /// Path to the TLS private key file (PEM).  Required when `tls_mode = "native"`.
    pub tls_key: Option<PathBuf>,
    /// Allowed CORS origins.  If empty, falls back to `localhost`-only defaults.
    /// Example: `["http://localhost:3000", "https://yourdomain.com"]`
    pub allowed_origins: Vec<String>,
    /// SSRF: hosts explicitly allowed even if their IPs are in private ranges.
    pub allowed_external_hosts: Vec<String>,
    /// CIDR ranges of trusted reverse proxies whose X-Forwarded-For header is
    /// honored for rate limiting. Empty list (default) means X-Forwarded-For
    /// is never trusted — the raw TCP peer address is always used.
    #[serde(default)]
    pub trusted_proxies: Vec<String>,
}

impl Default for SecurityConfig {
    fn default() -> Self {
        Self {
            permission_policy: PermissionPolicy::default(),
            tls_mode: TlsMode::Proxy,
            tls_cert: None,
            tls_key: None,
            allowed_origins: vec![
                "http://localhost:3000".to_owned(),
                "http://localhost:28847".to_owned(),
            ],
            allowed_external_hosts: Vec::new(),
            trusted_proxies: Vec::new(),
        }
    }
}

/// Agent runtime settings (e.g. context window size). Retired keys (`tool_scope`,
/// `tool_selection`, `model_selection`) in an older config are ignored.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentSection {
    /// Use Jev (TypeSafe) for memory ranking, shell risk and tool evaluation. Off by default: the harness then makes none of those calls.
    #[serde(default)]
    pub jev: bool,
    #[serde(default)]
    pub tool_evaluation: bool,
    /// Opt-in Main Auto routing, independent of the other Jev consumers.
    #[serde(default)]
    pub model_routing: ModelRoutingConfig,
    #[serde(default)]
    pub thinking_level: Option<String>,
    /// Upper bound on the context budget. A model whose catalog window is smaller uses its window. Defaults to 272,000.
    pub max_context_tokens: Option<usize>,
    /// Maximum number of react-loop iterations per run. Defaults to 25.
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
            model_routing: ModelRoutingConfig::default(),
            thinking_level: None,
            max_context_tokens: None,
            max_iterations: None,
            acknowledge_tool_work: true,
            auto_recovery: true,
        }
    }
}

/// The operator's approved roster for one connection. An empty roster cannot route.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct ModelRoutingConfig {
    pub enabled: bool,
    pub profile_id: String,
    pub candidates: Vec<ModelRoutingCandidate>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelRoutingCandidate {
    pub model: String,
    pub effort: String,
    /// Task suitability and relative cost/latency, supplied by the operator.
    pub description: String,
}

/// Configuration for a single external MCP server (HTTP/SSE transport).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct McpServerConfig {
    /// Display name for this server (e.g. "filesystem").
    pub name: String,
    /// SSE endpoint URL (e.g. "http://localhost:3100/sse").
    pub url: String,
    /// Optional Authorization header value (e.g. "Bearer sk-...").
    pub auth_header: Option<String>,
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

/// Where the `machine.*` commands look.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct CommandsConfig {
    /// Home folder `machine.*` measures and cleans; defaults to the user's home.
    pub machine_home: Option<PathBuf>,
    /// Folder `machine.scan` walks; defaults to the data volume.
    pub machine_scan_root: Option<PathBuf>,
    /// Persistent snapshot file for `machine.scan`; defaults to `<data_dir>/machine-disk-snapshot.json`.
    pub machine_snapshot_path: Option<PathBuf>,
}

/// Where to find the local CLIs RushDino drives as backends (Codex, Antigravity).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocalClisConfig {
    /// Searched before `PATH` and the usual install directories.
    #[serde(default)]
    pub bin_dirs: Vec<PathBuf>,
    /// The user home the CLIs run under: their sign-in files and home bin dirs, and the home
    /// whose hidden folders a shell may not write. Default the user's home.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<PathBuf>,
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
    /// Hours a proposal waits for the operator before it expires as "not now".
    pub approval_expiry_hours: u32,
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
            approval_expiry_hours: 336,
            min_opportunities: 5,
            low_compliance_percent: 30,
            harm_to_revert: 2,
            observation_window_days: 14,
            guidance_budget_chars: 2_000,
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

/// Bootstrap file injection limits for the system prompt.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct BootstrapConfig {
    /// Max characters per bootstrap file (default: 20 000).
    pub max_chars_per_file: Option<usize>,
    /// Max total characters for all bootstrap files combined (default: 150 000).
    pub max_total_chars: Option<usize>,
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
    pub brave_search_endpoint: String,
    /// models.dev catalog that says which wire API each OpenCode model speaks.
    #[serde(default = "default_opencode_metadata_url")]
    pub opencode_metadata_url: String,
    pub openai: ProviderModelConfig,
    pub anthropic: ProviderModelConfig,
    pub security: SecurityConfig,
    #[serde(default)]
    pub bootstrap: BootstrapConfig,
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
    #[serde(default)]
    pub commands: CommandsConfig,
    #[serde(default)]
    pub web: WebConfig,
    #[serde(default)]
    pub spaces: SpacesConfig,
}

/// `[spaces]`: the Spaces the operator switched on. Switching one on installs it first.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SpacesConfig {
    #[serde(default)]
    pub enabled: Vec<String>,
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
            brave_search_endpoint: "https://api.search.brave.com/res/v1/web/search".to_owned(),
            opencode_metadata_url: default_opencode_metadata_url(),
            openai: ProviderModelConfig {
                model: "gpt-6.2-sol".to_owned(),
            },
            anthropic: ProviderModelConfig {
                model: "claude-opus-5-5".to_owned(),
            },
            security: SecurityConfig::default(),
            bootstrap: BootstrapConfig::default(),
            agent: AgentSection::default(),
            mcp_servers: Vec::new(),
            local_clis: LocalClisConfig::default(),
            tracing: TracingConfig::default(),
            limits: LimitsConfig::default(),
            prompt: PromptConfig::default(),
            dreaming: DreamingConfig::default(),
            capabilities: CapabilitiesConfig::default(),
            compaction: CompactionConfig::default(),
            auto_compaction: AutoCompactionConfig::default(),
            commands: CommandsConfig::default(),
            web: WebConfig::default(),
            spaces: SpacesConfig::default(),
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

/// The browser workspace served by the server on its own listener.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct WebConfig {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    /// `Host` header values accepted besides `localhost:<port>` and `127.0.0.1:<port>`,
    /// such as a Tailscale Serve name (`box.tailnet.ts.net`).
    pub allowed_hosts: Vec<String>,
    /// Serves the frontend from this directory instead of the build embedded in the binary.
    pub assets_dir: Option<PathBuf>,
}

impl Default for WebConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            host: "127.0.0.1".to_owned(),
            port: 28848,
            allowed_hosts: Vec::new(),
            assets_dir: None,
        }
    }
}
