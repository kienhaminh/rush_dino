use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SandboxPolicy {
    pub version: String,
    pub sandbox: SandboxConfig,
    #[serde(default)]
    pub providers: Vec<CredentialProvider>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SandboxConfig {
    #[serde(default)]
    pub filesystem: FilesystemPolicy,
    #[serde(default)]
    pub process: ProcessPolicy,
    #[serde(default)]
    pub network: NetworkPolicy,
    #[serde(default)]
    pub inference: InferencePolicy,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum DefaultAction {
    Allow,
    #[default]
    Deny,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum AccessMode {
    #[default]
    ReadOnly,
    ReadWrite,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PathRule {
    pub path: PathBuf,
    #[serde(default)]
    pub mode: AccessMode,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct FilesystemPolicy {
    #[serde(default)]
    pub default: DefaultAction,
    #[serde(default)]
    pub allow: Vec<PathRule>,
    #[serde(default)]
    pub deny: Vec<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProcessPolicy {
    #[serde(default)]
    pub allow_privileged: bool,
    /// `0` means unlimited.
    #[serde(default = "default_max_concurrent")]
    pub max_concurrent: u32,
    #[serde(default)]
    pub deny_commands: Vec<String>,
}

fn default_max_concurrent() -> u32 {
    10
}

impl Default for ProcessPolicy {
    fn default() -> Self {
        Self {
            allow_privileged: false,
            max_concurrent: default_max_concurrent(),
            deny_commands: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum BlockBehavior {
    Prompt,
    #[default]
    Deny,
    HardStop,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NetworkRule {
    pub host: String,
    pub port: u16,
    /// Empty means all HTTP methods.
    #[serde(default)]
    pub methods: Vec<String>,
    /// Empty means all URL paths.
    #[serde(default)]
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct NetworkPolicy {
    #[serde(default)]
    pub default: DefaultAction,
    #[serde(default)]
    pub on_block: BlockBehavior,
    #[serde(default)]
    pub allow: Vec<NetworkRule>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InferencePolicy {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub route_via: String,
    #[serde(default)]
    pub strip_agent_credentials: bool,
    #[serde(default)]
    pub inject_provider: String,
}

fn default_true() -> bool {
    true
}

impl Default for InferencePolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            route_via: String::new(),
            strip_agent_credentials: false,
            inject_provider: String::new(),
        }
    }
}

/// Named env-var injections (`${secret:key}` placeholders supported).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CredentialProvider {
    pub name: String,
    #[serde(default)]
    pub inject: HashMap<String, String>,
}
