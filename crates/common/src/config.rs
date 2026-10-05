use std::{collections::HashMap, fs, path::Path, path::PathBuf};

use figment::{
    providers::{Env, Format, Serialized, Toml},
    Figment,
};
use serde::{Deserialize, Serialize};

use crate::{error::Result, init};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Ollama,
    /// Accepts legacy "openai_codex" / "codex" values from older configs.
    #[serde(alias = "openai_codex", alias = "codex")]
    OpenAI,
    OpenRouter,
    Anthropic,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AuthMethod {
    ApiKey,
    OAuth,
    None,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProviderProfile {
    pub id: String,
    pub name: String,
    pub provider_kind: Provider,
    pub auth_method: AuthMethod,
    pub default_model: String,
    pub base_url: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProfileSecrets {
    pub api_key: Option<String>,
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    pub token_expires_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderModelConfig {
    pub model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OllamaConfig {
    pub base_url: String,
    pub model: String,
}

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

/// Security-related settings for the HTTP server.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecurityConfig {
    /// TLS mode: `"proxy"` (default) or `"native"`.
    pub tls_mode: TlsMode,
    /// Path to the TLS certificate file (PEM).  Required when `tls_mode = "native"`.
    pub tls_cert: Option<PathBuf>,
    /// Path to the TLS private key file (PEM).  Required when `tls_mode = "native"`.
    pub tls_key: Option<PathBuf>,
    /// Allowed CORS origins.  If empty, falls back to `localhost`-only defaults.
    /// Example: `["http://localhost:3000", "https://yourdomain.com"]`
    pub allowed_origins: Vec<String>,
    /// Whether HMAC-SHA256 authentication is required on all API requests.
    /// Defaults to `false` so existing installs keep working until they opt in.
    pub hmac_auth_enabled: bool,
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
            tls_mode: TlsMode::Proxy,
            tls_cert: None,
            tls_key: None,
            allowed_origins: vec![
                "http://localhost:3000".to_owned(),
                "http://localhost:28847".to_owned(),
            ],
            hmac_auth_enabled: false,
            allowed_external_hosts: Vec::new(),
            trusted_proxies: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ShellExecSandboxConfig {
    pub enabled: bool,
    pub workspace_root: PathBuf,
    pub allow_network: bool,
    pub extra_write_roots: Vec<PathBuf>,
}

impl Default for ShellExecSandboxConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            workspace_root: PathBuf::from("workspaces"),
            allow_network: false,
            extra_write_roots: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExecutionConfig {
    pub shell_exec_sandbox: ShellExecSandboxConfig,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ToolSelection {
    Agent,
    #[default]
    Jev,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ModelSelection {
    #[default]
    Manual,
    Auto,
}

impl ModelSelection {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Auto => "auto",
        }
    }
}

/// Agent runtime settings (e.g. context window size).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentSection {
    #[serde(default = "default_tool_evaluation")]
    pub tool_evaluation: bool,
    #[serde(default)]
    pub tool_selection: ToolSelection,
    #[serde(default)]
    pub model_selection: ModelSelection,
    #[serde(default)]
    pub thinking_level: Option<String>,
    pub max_context_tokens: Option<usize>,
    /// Maximum number of react-loop iterations per run. Defaults to 10.
    /// Increase this for long-running tasks that require many tool calls.
    pub max_iterations: Option<usize>,
}

fn default_tool_evaluation() -> bool {
    true
}

impl Default for AgentSection {
    fn default() -> Self {
        Self {
            tool_evaluation: true,
            tool_selection: Default::default(),
            model_selection: Default::default(),
            thinking_level: None,
            max_context_tokens: None,
            max_iterations: None,
        }
    }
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

/// Bounds on command outputs and task artifacts (ADR 0006).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct CommandsConfig {
    pub artifact_max_bytes: u64,
    /// Live artifact bytes one task may hold.
    pub task_artifact_max_bytes: u64,
    /// Larger result data is stored as a task artifact.
    pub inline_result_max_bytes: usize,
    pub process: ProcessConfig,
    /// Home folder `machine.*` measures and cleans; defaults to the user's home.
    pub machine_home: Option<PathBuf>,
    /// Folder `machine.scan` walks; defaults to the data volume.
    pub machine_scan_root: Option<PathBuf>,
}

impl Default for CommandsConfig {
    fn default() -> Self {
        Self {
            artifact_max_bytes: 20 << 20,
            task_artifact_max_bytes: 200 << 20,
            inline_result_max_bytes: 32 << 10,
            process: ProcessConfig::default(),
            machine_home: None,
            machine_scan_root: None,
        }
    }
}

/// The confined `exec.process` backend. Off unless enabled on a qualified
/// host with a verified Supervisor.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ProcessConfig {
    pub enabled: bool,
    /// Defaults to `rushdino-supervisor` next to the server executable.
    pub supervisor_path: Option<PathBuf>,
    /// Read-only roots (toolchains, SDKs) every domain may read and execute.
    pub read_roots: Vec<PathBuf>,
    /// stdout and stderr bytes kept per execution; more stops it.
    pub output_max_bytes: u64,
    pub supervisor_idle_exit_secs: u64,
    /// Processes one task may hold at once, counting any not yet confirmed stopped.
    pub max_active_per_task: u32,
}

impl Default for ProcessConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            supervisor_path: None,
            read_roots: Vec::new(),
            output_max_bytes: 8 << 20,
            supervisor_idle_exit_secs: 60,
            max_active_per_task: 2,
        }
    }
}

/// Local coding-agent CLIs (Claude Code, Codex, ...).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CodingAgentsConfig {
    /// Searched before `PATH` and the usual install directories.
    #[serde(default)]
    pub bin_dirs: Vec<PathBuf>,
}

/// Spend caps, failure limits and loop guards for autonomous work.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct LimitsConfig {
    /// USD per local calendar day across all API-key calls to priced models;
    /// `None` disables the cap.
    pub daily_usd_global: Option<f64>,
    /// USD per local calendar day for each Project without its own override.
    pub daily_usd_per_project: Option<f64>,
    /// Consecutive failed runs after which a cron job or Agent is paused.
    #[serde(default = "default_consecutive_failures_before_pause")]
    pub consecutive_failures_before_pause: u32,
    /// Identical tool calls in a row that stop a turn as `loop_stall`.
    pub repeated_tool_calls: usize,
}

fn default_consecutive_failures_before_pause() -> u32 {
    3
}

impl Default for LimitsConfig {
    fn default() -> Self {
        Self {
            daily_usd_global: None,
            daily_usd_per_project: None,
            consecutive_failures_before_pause: default_consecutive_failures_before_pause(),
            repeated_tool_calls: 3,
        }
    }
}

/// Trials of an Experiment (ADR 0007); metered under the `experiment` origin
/// and still bound by the global caps.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ExperimentsConfig {
    /// USD per local calendar day for priced API-key Trial calls; `None` disables the cap.
    pub daily_usd: Option<f64>,
    /// Trials per input and Variant.
    pub repeats: u32,
    /// Trials of one input running at the same time.
    pub max_parallel: usize,
    /// Largest manifested workspace a Trial copies.
    pub max_workspace_bytes: u64,
    pub max_workspace_files: u64,
    /// Days a finished Trial's diff artifact is kept.
    pub artifact_retention_days: u32,
}

impl Default for ExperimentsConfig {
    fn default() -> Self {
        Self {
            daily_usd: Some(5.0),
            repeats: 3,
            max_parallel: 2,
            max_workspace_bytes: 1 << 30,
            max_workspace_files: 20_000,
            artifact_retention_days: 7,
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
            threshold: 0.75,
            keep_recent: 0.40,
        }
    }
}

/// Prompt Epoch settings.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PromptConfig {
    #[serde(default, deserialize_with = "deserialize_epoch_retention_days")]
    pub epoch_retention_days: u32,
    /// How long a provider keeps a prompt cached after its last request. While it is warm, a
    /// conversation does not take up changes its own agent made (`USER.md`, skills).
    #[serde(default = "default_cache_ttl_secs")]
    pub cache_ttl_secs: u64,
}

impl Default for PromptConfig {
    fn default() -> Self {
        Self {
            epoch_retention_days: 0,
            cache_ttl_secs: default_cache_ttl_secs(),
        }
    }
}

fn default_cache_ttl_secs() -> u64 {
    300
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

/// Bootstrap file injection limits for the system prompt.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct BootstrapConfig {
    /// Max characters per bootstrap file (default: 20 000).
    pub max_chars_per_file: Option<usize>,
    /// Max total characters for all bootstrap files combined (default: 150 000).
    pub max_total_chars: Option<usize>,
}

/// Local knowledge graph settings. Facts are extracted by the active provider
/// and stored in the application database.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnowledgeGraphConfig {
    pub enabled: bool,
    pub auto_context: bool,
    pub max_context_facts: u32,
    pub max_extraction_chars: u32,
}

impl Default for KnowledgeGraphConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            auto_context: true,
            max_context_facts: 12,
            max_extraction_chars: 4_000,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct TelegramConfig {
    pub enabled: bool,
    pub allowed_user_ids: Vec<i64>,
    pub api_base_url: String,
    pub allowed_group_ids: Vec<i64>,
    pub group_response_mode: TelegramGroupResponseMode,
    pub group_cooldown_secs: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum TelegramGroupResponseMode {
    #[default]
    Selective,
    MentionsOnly,
}

impl Default for TelegramConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            allowed_user_ids: Vec::new(),
            api_base_url: "https://api.telegram.org".to_owned(),
            allowed_group_ids: Vec::new(),
            group_response_mode: TelegramGroupResponseMode::Selective,
            group_cooldown_secs: 60,
        }
    }
}

impl TelegramConfig {
    pub fn validate(&self) -> crate::Result<()> {
        if self
            .allowed_user_ids
            .iter()
            .any(|id| *id <= 0 || *id > 4_503_599_627_370_495)
        {
            return Err(crate::AppError::Validation(
                "telegram.allowed_user_ids must contain positive Telegram user IDs no larger than 2^52-1".to_owned(),
            ));
        }
        if self
            .allowed_group_ids
            .iter()
            .any(|id| *id >= 0 || *id < -4_503_599_627_370_495)
        {
            return Err(crate::AppError::Validation(
                "telegram.allowed_group_ids must contain negative Telegram group IDs no smaller than -(2^52-1)".to_owned(),
            ));
        }
        if !(10..=3_600).contains(&self.group_cooldown_secs) {
            return Err(crate::AppError::Validation(
                "telegram.group_cooldown_secs must be between 10 and 3600 seconds".to_owned(),
            ));
        }

        let parsed = reqwest::Url::parse(self.api_base_url.trim()).map_err(|_| {
            crate::AppError::Validation("telegram.api_base_url is invalid".to_owned())
        })?;
        let local_http = parsed.scheme() == "http"
            && (parsed.host_str() == Some("localhost")
                || parsed
                    .host_str()
                    .and_then(|host| host.parse::<std::net::IpAddr>().ok())
                    .is_some_and(|ip| ip.is_loopback()));
        let official_https = parsed.scheme() == "https"
            && parsed.host_str() == Some("api.telegram.org")
            && parsed.port_or_known_default() == Some(443);
        if (!local_http && !official_https)
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.query().is_some()
            || parsed.fragment().is_some()
            || !matches!(parsed.path(), "" | "/")
        {
            return Err(crate::AppError::Validation(
                "telegram.api_base_url must be https://api.telegram.org or an HTTP loopback URL"
                    .to_owned(),
            ));
        }
        Ok(())
    }
}

pub fn validate_telegram_bot_token(token: &str) -> crate::Result<()> {
    let Some((bot_id, secret)) = token.trim().split_once(':') else {
        return Err(crate::AppError::Validation(
            "credentials.telegram_bot_token is not a valid Telegram bot token".to_owned(),
        ));
    };
    let parsed_bot_id = bot_id.parse::<u64>().ok();
    if parsed_bot_id.is_none_or(|id| id == 0 || id > 4_503_599_627_370_495)
        || secret.len() < 20
        || secret.len() > 128
        || !secret
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return Err(crate::AppError::Validation(
            "credentials.telegram_bot_token is not a valid Telegram bot token".to_owned(),
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundModel {
    pub profile_id: String,
    #[serde(default)]
    pub model: String,
}

impl BackgroundModel {
    pub fn new(profile_id: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            profile_id: profile_id.into(),
            model: model.into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub host: String,
    pub port: u16,
    pub log_level: String,
    pub active_provider: Provider,
    pub profiles: Vec<ProviderProfile>,
    #[serde(default)]
    pub background_model: Option<BackgroundModel>,
    pub fallback_profile_ids: Vec<String>,
    pub data_dir: PathBuf,
    pub db_path: PathBuf,
    pub brave_search_endpoint: String,
    pub ollama: OllamaConfig,
    pub openai: ProviderModelConfig,
    pub anthropic: ProviderModelConfig,
    pub security: SecurityConfig,
    pub execution: ExecutionConfig,
    pub knowledge_graph: KnowledgeGraphConfig,
    #[serde(default)]
    pub bootstrap: BootstrapConfig,
    #[serde(default)]
    pub agent: AgentSection,
    /// External MCP servers connected via HTTP/SSE.
    /// Tools discovered from these servers are available to all agents automatically.
    #[serde(default)]
    pub mcp_servers: Vec<McpServerConfig>,
    #[serde(default)]
    pub coding_agents: CodingAgentsConfig,
    #[serde(default)]
    pub tracing: TracingConfig,
    #[serde(default)]
    pub limits: LimitsConfig,
    #[serde(default)]
    pub prompt: PromptConfig,
    #[serde(default)]
    pub experiments: ExperimentsConfig,
    #[serde(default)]
    pub capabilities: CapabilitiesConfig,
    #[serde(default)]
    pub compaction: CompactionConfig,
    #[serde(default)]
    pub commands: CommandsConfig,
    #[serde(default)]
    pub telegram: TelegramConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        let home = init::default_home_dir();
        Self {
            host: "127.0.0.1".to_owned(),
            port: 28847,
            log_level: "info".to_owned(),
            active_provider: Provider::Ollama,
            profiles: Vec::new(),
            background_model: None,
            fallback_profile_ids: Vec::new(),
            db_path: home.join("data.db"),
            data_dir: home,
            brave_search_endpoint: "https://api.search.brave.com/res/v1/web/search".to_owned(),
            ollama: OllamaConfig {
                base_url: "http://localhost:11434/v1".to_owned(),
                model: "llama3.2:latest".to_owned(),
            },
            openai: ProviderModelConfig {
                model: "gpt-5.6-terra".to_owned(),
            },
            anthropic: ProviderModelConfig {
                model: "claude-sonnet-5".to_owned(),
            },
            security: SecurityConfig::default(),
            execution: ExecutionConfig::default(),
            knowledge_graph: KnowledgeGraphConfig::default(),
            bootstrap: BootstrapConfig::default(),
            agent: AgentSection::default(),
            mcp_servers: Vec::new(),
            coding_agents: CodingAgentsConfig::default(),
            tracing: TracingConfig::default(),
            limits: LimitsConfig::default(),
            prompt: PromptConfig::default(),
            experiments: ExperimentsConfig::default(),
            capabilities: CapabilitiesConfig::default(),
            compaction: CompactionConfig::default(),
            commands: CommandsConfig::default(),
            telegram: TelegramConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CredentialsConfig {
    #[serde(default)]
    pub profiles: HashMap<String, ProfileSecrets>,
    pub openai_api_key: Option<String>,
    pub anthropic_api_key: Option<String>,
    pub brave_api_key: Option<String>,
    pub typesafe_api_key: Option<String>,
    /// Gemini API key for image generation.
    pub gemini_api_key: Option<String>,
    /// HMAC-SHA256 API secret (hex-encoded 256-bit key).  Generated on `rushdino init`.
    pub api_secret: Option<String>,
    #[serde(default)]
    pub telegram_bot_token: Option<String>,
}

impl CredentialsConfig {
    pub fn effective_openai_key(&self) -> Option<&str> {
        if let Some(key) = self
            .openai_api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
        {
            return Some(key);
        }
        for secret in self.profiles.values() {
            if let Some(key) = secret
                .api_key
                .as_deref()
                .map(str::trim)
                .filter(|k| !k.is_empty())
            {
                if key.starts_with("sk-proj-")
                    || (key.starts_with("sk-") && !key.starts_with("sk-ant-"))
                {
                    return Some(key);
                }
            }
        }
        None
    }

    pub fn effective_anthropic_key(&self) -> Option<&str> {
        if let Some(key) = self
            .anthropic_api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
        {
            return Some(key);
        }
        for secret in self.profiles.values() {
            if let Some(key) = secret
                .api_key
                .as_deref()
                .map(str::trim)
                .filter(|k| !k.is_empty())
            {
                if key.starts_with("sk-ant-") {
                    return Some(key);
                }
            }
        }
        None
    }

    pub fn effective_openai_oauth(&self) -> Option<&str> {
        for secret in self.profiles.values() {
            if let Some(token) = secret
                .access_token
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
            {
                if token.split('.').count() == 3 {
                    return Some(token);
                }
            }
        }
        None
    }

    pub fn effective_anthropic_oauth(&self) -> Option<&str> {
        for secret in self.profiles.values() {
            if let Some(token) = secret
                .access_token
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
            {
                if token.starts_with("sk-ant-oat") {
                    return Some(token);
                }
            }
        }
        None
    }
}

impl AppConfig {
    pub fn load() -> Result<Self> {
        let home = init::default_home_dir();
        let config_path = home.join("config.toml");
        Self::load_from_path(&config_path)
    }

    pub fn load_and_reconcile() -> Result<Self> {
        let home = init::canonical_home_dir();
        let config_path = home.join("config.toml");

        if std::env::var_os("RUSH_DINO_TRANSIENT_CONFIG").is_some() {
            let mut persisted = Self::load_from_path_without_environment(&config_path)?;
            reconcile_storage_paths(&mut persisted, &home)?;
            persisted.save_to_path(&config_path)?;

            let mut runtime = Self::load_from_path(&config_path)?;
            reconcile_storage_paths(&mut runtime, &home)?;
            return Ok(runtime);
        }

        let mut config = Self::load_from_path(&config_path)?;
        reconcile_storage_paths(&mut config, &home)?;
        config.save_to_path(&config_path)?;
        Ok(config)
    }

    pub fn load_from_path(path: &Path) -> Result<Self> {
        Self::load_from_path_with_environment(path, true)
    }

    fn load_from_path_without_environment(path: &Path) -> Result<Self> {
        Self::load_from_path_with_environment(path, false)
    }

    fn load_from_path_with_environment(path: &Path, include_environment: bool) -> Result<Self> {
        let mut figment = Figment::from(Serialized::defaults(Self::default()));
        if path.exists() {
            let raw = fs::read_to_string(path)?;
            let normalized = normalize_legacy_config_toml(&raw);
            figment = figment.merge(Toml::string(&normalized));
        }
        if include_environment {
            figment = figment.merge(Env::prefixed("RUSHDINO_").split("__"));
        }
        Ok(figment.extract()?)
    }

    pub fn save_to_path(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let serialized = toml::to_string(self)
            .map_err(|e| crate::AppError::Validation(format!("failed to serialize config: {e}")))?;
        let tmp_path = path.with_extension("tmp");
        fs::write(&tmp_path, &serialized)?;
        fs::rename(&tmp_path, path)?;
        Ok(())
    }
}

fn reconcile_storage_paths(config: &mut AppConfig, home: &Path) -> Result<()> {
    let canonical_data_dir = init::canonical_data_dir(home);
    let canonical_db_path = init::canonical_db_path(home);
    let current_data_dir = absolute_from_home(&config.data_dir, home);
    let current_db_path = absolute_from_home(&config.db_path, home);

    let data_outside_home = !is_within_home(&current_data_dir, home);
    let db_outside_home = !is_within_home(&current_db_path, home);
    if !data_outside_home && !db_outside_home {
        return Ok(());
    }

    fs::create_dir_all(&canonical_data_dir)?;
    if data_outside_home {
        for dir in ["agents", "skills", "documents", "memory", "plugins", "logs"] {
            copy_dir_if_missing(&current_data_dir.join(dir), &canonical_data_dir.join(dir))?;
        }
    }

    if db_outside_home && current_db_path.exists() && !canonical_db_path.exists() {
        if let Some(parent) = canonical_db_path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(&current_db_path, &canonical_db_path)?;
    }

    config.data_dir = canonical_data_dir;
    config.db_path = canonical_db_path;
    Ok(())
}

fn absolute_from_home(path: &Path, home: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        home.join(path)
    }
}

fn is_within_home(path: &Path, home: &Path) -> bool {
    path.starts_with(home)
}

fn copy_dir_if_missing(src: &Path, dst: &Path) -> Result<()> {
    if !src.exists() || !src.is_dir() {
        return Ok(());
    }

    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if src_path.is_dir() {
            copy_dir_if_missing(&src_path, &dst_path)?;
        } else if !dst_path.exists() {
            if let Some(parent) = dst_path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

fn normalize_legacy_config_toml(raw: &str) -> String {
    let normalized = raw.replace("\n[codex]\n", "\n[openai_codex]\n");
    let Ok(mut value) = normalized.parse::<toml::Value>() else {
        return normalized;
    };
    let Some(table) = value.as_table_mut() else {
        return normalized;
    };
    let Some(previous) = table.remove("default_profile_id") else {
        return normalized;
    };
    if !table.contains_key("background_model") {
        if let Some(id) = previous.as_str().map(str::trim).filter(|id| !id.is_empty()) {
            let model = table
                .get("profiles")
                .and_then(toml::Value::as_array)
                .and_then(|profiles| {
                    profiles
                        .iter()
                        .find(|profile| profile.get("id").and_then(toml::Value::as_str) == Some(id))
                })
                .and_then(|profile| profile.get("default_model"))
                .and_then(toml::Value::as_str)
                .or_else(|| {
                    table
                        .get(id)
                        .and_then(|provider| provider.get("model"))
                        .and_then(toml::Value::as_str)
                })
                .unwrap_or("")
                .to_owned();
            let mut choice = toml::Table::new();
            choice.insert("profile_id".into(), toml::Value::String(id.to_owned()));
            choice.insert("model".into(), toml::Value::String(model));
            table.insert("background_model".into(), toml::Value::Table(choice));
        }
    }
    toml::to_string(&value).unwrap_or(normalized)
}

impl CredentialsConfig {
    pub fn load() -> Result<Self> {
        let home = init::default_home_dir();
        let path = home.join("credentials.toml");
        Ok(Self::load_from_path(&path)?.with_env_fallbacks())
    }

    pub fn load_from_path(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let figment = Figment::from(Serialized::defaults(Self::default())).merge(Toml::file(path));
        Ok(figment.extract()?)
    }

    /// Fill in missing credential values from well-known environment variables.
    /// Call this after `load` / `load_from_path` to support `BRAVE_API_KEY`,
    /// `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`, and
    /// `TELEGRAM_BOT_TOKEN` env vars as
    /// fallbacks when `credentials.toml` doesn't contain them.
    pub fn with_env_fallbacks(mut self) -> Self {
        let env_fallback = |field: &mut Option<String>, var: &str| {
            if field.as_deref().unwrap_or_default().is_empty() {
                if let Ok(val) = std::env::var(var) {
                    if !val.is_empty() {
                        *field = Some(val);
                    }
                }
            }
        };
        env_fallback(&mut self.brave_api_key, "BRAVE_API_KEY");
        env_fallback(&mut self.typesafe_api_key, "TYPESAFE_API_KEY");
        env_fallback(&mut self.openai_api_key, "OPENAI_API_KEY");
        env_fallback(&mut self.anthropic_api_key, "ANTHROPIC_API_KEY");
        env_fallback(&mut self.gemini_api_key, "GEMINI_API_KEY");
        env_fallback(&mut self.telegram_bot_token, "TELEGRAM_BOT_TOKEN");
        if let Ok(secret) = std::env::var("RUSH_DINO_API_SECRET") {
            if !secret.is_empty() {
                self.api_secret = Some(secret);
            }
        }
        self
    }

    pub fn save_to_path(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }

        let serialized = toml::to_string(self).map_err(|e| {
            crate::AppError::Validation(format!("failed to serialize credentials: {e}"))
        })?;
        let tmp_path = path.with_extension("tmp");
        // The rename replaces the owner-only file created by `init`, so the
        // replacement must be owner-only from creation or secrets become
        // readable by other local users.
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            options.mode(0o600);
            // `mode` only applies on creation; tighten a leftover tmp file too.
            if tmp_path.exists() {
                fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600))?;
            }
        }
        std::io::Write::write_all(&mut options.open(&tmp_path)?, serialized.as_bytes())?;
        fs::rename(tmp_path, path)?;
        Ok(())
    }
}
