pub mod agents;
pub mod asset_sync;
pub mod cleanup_manifests;
pub mod config;
pub mod dashboard_auth;
pub mod db;
pub mod error;
pub mod init;
pub mod models;
pub mod orchestration;
pub mod release_check;
pub mod rich_content;
pub mod skills;
pub mod templates;

pub use config::{
    AppConfig, ChannelAccessConfig, CredentialsConfig, DmPolicy, ExecutionConfig, McpServerConfig,
    Provider, ShellExecSandboxConfig,
};
pub use error::{AppError, Result};
pub use orchestration::{
    command_digest, parse_probe, parse_probe_reply, parse_resume, CreateWorkCommand,
    FakeProbeConfig, FixtureModel, OrchestrationConfig, PilotApprovedTest, PilotBudget,
    PilotCliAuthMode, PilotCliVersionPolicy, PilotConfig, PilotConnectionProfile,
    PilotNetworkPolicy, PilotScope, PilotSetupError, PilotSetupErrorCode, PilotWorkspace,
    ProbeCapability, ProbeClass, ProbeCommand, ProbeOutcome, ProbeReply, ProbeTask, ResumeCommand,
    ResumeOperation, ResumePayload,
};
pub use rich_content::{LinkTarget, RichContent, RichContentBlock, TextFormat};

#[cfg(test)]
mod tests;
