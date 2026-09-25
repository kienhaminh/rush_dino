//! Public, serializable configuration types for bounded orchestration setup.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Opt-in orchestration setup nested under [`crate::config::AppConfig`].
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OrchestrationConfig {
    #[serde(default)]
    pub pilot: Option<PilotConfig>,
}

/// Versioned setup and policy data. This type does not start runs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PilotConfig {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub exclusive: bool,
    #[serde(default)]
    pub test_mode: bool,
    #[serde(default)]
    pub workspaces: Vec<PilotWorkspace>,
    #[serde(default)]
    pub scopes: Vec<PilotScope>,
    #[serde(default)]
    pub budgets: Vec<PilotBudget>,
    #[serde(default)]
    pub connection_profiles: Vec<PilotConnectionProfile>,
    /// Test-mode only: directory of named barrier/fault files the server honors at
    /// fixed launch and cancel points, so integration tests can force exact interleavings.
    #[serde(default)]
    pub test_barrier_dir: Option<PathBuf>,
}

/// A canonical local repository and its approved bounds.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PilotWorkspace {
    /// Stable, non-path identifier used by setup APIs.
    #[serde(default)]
    pub id: String,
    /// Absolute, canonical repository root that exists on this host.
    #[serde(default)]
    pub root: PathBuf,
    #[serde(default)]
    pub allowed_base_refs: Vec<String>,
    /// Relative paths the future runner may edit.
    #[serde(default)]
    pub editable_paths: Vec<PathBuf>,
    #[serde(default)]
    pub tests: Vec<PilotApprovedTest>,
    #[serde(default)]
    pub required_toolchains: Vec<String>,
    #[serde(default)]
    pub required_inputs: Vec<PathBuf>,
    #[serde(default)]
    pub scope_id: String,
    #[serde(default)]
    pub budget_id: String,
    /// Order is significant when a future runner selects a connection.
    #[serde(default)]
    pub connection_profile_ids: Vec<String>,
}

/// One named, exact-argv test approved for a workspace.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PilotApprovedTest {
    #[serde(default)]
    pub id: String,
    /// Exact argument vector; never interpreted by a shell.
    #[serde(default)]
    pub argv: Vec<String>,
    /// Relative working directory contained by the workspace root.
    #[serde(default)]
    pub cwd: PathBuf,
    /// Names of environment variables a future runner may pass to this test.
    #[serde(default)]
    pub allowed_env_names: Vec<String>,
}

/// Allowed operations, tools, and network access for a workspace.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PilotScope {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub allowed_operations: Vec<String>,
    #[serde(default)]
    pub allowed_tools: Vec<String>,
    pub network_policy: PilotNetworkPolicy,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum PilotNetworkPolicy {
    Denied,
    Allowlist { hosts: Vec<String> },
    Unrestricted,
}

/// Positive resource ceilings for a future pilot run.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PilotBudget {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub max_attempts: u32,
    #[serde(default)]
    pub max_tokens: u64,
    #[serde(default)]
    pub max_wall_time_seconds: u64,
    #[serde(default)]
    pub max_planning_attempts: u32,
    #[serde(default)]
    pub max_active_processes: u32,
    #[serde(default)]
    pub max_plan_nodes: u32,
    #[serde(default)]
    pub max_output_bytes: u64,
    #[serde(default)]
    pub max_artifact_bytes: u64,
    pub max_cost_usd: Option<f64>,
}

/// A named API, native CLI installation, or explicitly test-only connection.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PilotConnectionProfile {
    NativeCli {
        #[serde(default)]
        id: String,
        #[serde(default)]
        installation_id: String,
        #[serde(default)]
        executable: PathBuf,
        version_policy: PilotCliVersionPolicy,
        auth_mode: PilotCliAuthMode,
        #[serde(default)]
        home: PathBuf,
        config_dir: Option<PathBuf>,
    },
    Api {
        #[serde(default)]
        id: String,
        #[serde(default)]
        provider_profile_id: String,
    },
    Fake {
        #[serde(default)]
        id: String,
        /// Optional test-only process configuration. Missing stays unknown for
        /// older fake profiles and never implies that a probe is ready.
        #[serde(default)]
        probe: Option<FakeProbeConfig>,
    },
}

impl PilotConnectionProfile {
    pub fn id(&self) -> &str {
        match self {
            Self::NativeCli { id, .. } | Self::Api { id, .. } | Self::Fake { id, .. } => id,
        }
    }
}

/// Explicit paths and bounded permissions for a versioned external fake CLI.
/// This is accepted only in pilot test mode and contains no environment values.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FakeProbeConfig {
    #[serde(default)]
    pub executable: PathBuf,
    #[serde(default)]
    pub home: PathBuf,
    #[serde(default)]
    pub config_dir: PathBuf,
    #[serde(default)]
    pub path: Vec<PathBuf>,
    #[serde(default)]
    pub account_id: String,
    #[serde(default)]
    pub keychain_scope: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub allowed_classes: Vec<ProbeClass>,
    #[serde(default)]
    pub timeout_ms: u64,
    #[serde(default)]
    pub max_output_bytes: u64,
    #[serde(default)]
    pub freshness_seconds: u64,
    #[serde(default)]
    pub setup_budget_id: String,
}

/// A bounded D2 readiness observation class.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ProbeClass {
    Metadata,
    Protocol,
    Auth,
    Inference,
    Tool,
    Lifecycle,
}

impl ProbeClass {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Metadata => "metadata",
            Self::Protocol => "protocol",
            Self::Auth => "auth",
            Self::Inference => "inference",
            Self::Tool => "tool",
            Self::Lifecycle => "lifecycle",
        }
    }
}

/// The Work role whose readiness is being checked.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ProbeTask {
    Planner,
    Code,
    Test,
    Review,
}

impl ProbeTask {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Planner => "planner",
            Self::Code => "code",
            Self::Test => "test",
            Self::Review => "review",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum PilotCliVersionPolicy {
    Any,
    Exact { version: String },
    Minimum { version: String },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PilotCliAuthMode {
    Inherited,
    Isolated,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PilotSetupErrorCode {
    UnsupportedVersion,
    ExecutionUnsupported,
    MissingRequiredList,
    InvalidId,
    DuplicateId,
    InvalidPath,
    PathNotFound,
    NotRepositoryRoot,
    PathEscapesWorkspace,
    InvalidReference,
    InvalidArgumentVector,
    InvalidEnvironmentName,
    InvalidRequirement,
    InvalidBudget,
    MissingReference,
    InvalidNetworkPolicy,
    InvalidConnectionProfile,
    UnknownProviderProfile,
    FakeRequiresTestMode,
    TestBarrierRequiresTestMode,
}

/// A sanitized validation error; fields and messages never include config values.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PilotSetupError {
    pub code: PilotSetupErrorCode,
    pub field: &'static str,
    pub message: &'static str,
}
