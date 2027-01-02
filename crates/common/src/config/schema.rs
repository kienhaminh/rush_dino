use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::ProviderProfile;
use crate::init;

/// Default Layer 2 secret-protection presets enabled in `[sandbox]`.
pub const DEFAULT_SANDBOX_PRESETS: &[&str] =
    &["ssh", "cloud", "package_tokens", "browsers", "dotenv"];

fn default_sandbox_presets() -> Vec<String> {
    DEFAULT_SANDBOX_PRESETS
        .iter()
        .map(|preset| (*preset).to_owned())
        .collect()
}

/// Configurable 3-layer machine-wide sandbox settings in `config.toml` under `[sandbox]`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SandboxSection {
    #[serde(default = "default_sandbox_presets")]
    pub presets: Vec<String>,
    #[serde(default)]
    pub deny_read: Vec<String>,
    #[serde(default)]
    pub deny_write: Vec<String>,
    #[serde(default)]
    pub allow_read: Vec<String>,
    #[serde(default)]
    pub allow_hosts: Vec<String>,
}

impl Default for SandboxSection {
    fn default() -> Self {
        Self {
            presets: default_sandbox_presets(),
            deny_read: Vec::new(),
            deny_write: Vec::new(),
            allow_read: Vec::new(),
            allow_hosts: Vec::new(),
        }
    }
}

impl SandboxSection {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Agent runtime settings. Retired keys in older configs are ignored on load and omitted on save.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentSection {
    #[serde(default)]
    pub thinking_level: Option<String>,
    /// Maximum number of react-loop iterations per run.
    #[serde(default)]
    pub max_iterations: Option<usize>,
}

/// External MCP server configuration connected via HTTP/SSE.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct McpServerConfig {
    pub name: String,
    pub url: String,
    pub auth_header: Option<String>,
    /// Whether the operator signs in to this server with OAuth (grant lives in `credentials.toml`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub oauth: bool,
    /// Scopes requested at sign-in; empty requests whatever the server advertises.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scopes: Vec<String>,
    /// Reached via the GitHub account signed in on the server host.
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

/// Main chat's saved picker choice: the model a profile runs when a run names none.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ChatModelChoice {
    pub profile_id: String,
    pub model: String,
}

/// Legacy saved choice with no explicit model while following the profile's default model.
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
    /// Optional model override used by nightly/manual Dreaming runs (`None` follows default chat).
    #[serde(default, deserialize_with = "complete_chat_model_choice")]
    pub dream_model_choice: Option<ChatModelChoice>,
    pub data_dir: PathBuf,
    pub db_path: PathBuf,
    #[serde(default)]
    pub agent: AgentSection,
    /// External MCP servers connected via HTTP/SSE.
    #[serde(default)]
    pub mcp_servers: Vec<McpServerConfig>,
    /// 3-zone machine-wide sandbox configuration.
    #[serde(default, skip_serializing_if = "SandboxSection::is_default")]
    pub sandbox: SandboxSection,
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
            dream_model_choice: None,
            db_path: home.join("data.db"),
            data_dir: home,
            agent: AgentSection::default(),
            mcp_servers: Vec::new(),
            sandbox: SandboxSection::default(),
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
