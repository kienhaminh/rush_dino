//! In-process backend tools that depend on server-owned modules (`SpaceHost`, Space domain
//! services, and `LocalCliProbe`), injected into `AgentEngine` without looping back over HTTP.

use std::{path::PathBuf, sync::Arc};

use rushdino_agent::tool_registry::{Tool, ToolContributor, ToolSource};
use rushdino_common::{config::Provider, AppError, Result};

use crate::spaces::SpaceHost;

pub mod build;
pub mod capabilities;
pub mod channels;
pub mod design;
pub mod office;
pub mod research;
pub mod spaces;

/// Server-owned core tools exposed to Main and teammates regardless of enabled Spaces.
pub struct ServerCoreToolContributor {
    pub pool: Arc<sqlx::SqlitePool>,
    pub channel_platforms: crate::channels::ChannelPlatformSlot,
    pub spaces: Option<Arc<SpaceHost>>,
    pub config_path: PathBuf,
    pub credentials_path: PathBuf,
    pub effective_profile_id: Option<String>,
    pub effective_provider_kind: Option<Provider>,
}

impl ToolContributor for ServerCoreToolContributor {
    fn source(&self) -> ToolSource {
        ToolSource::ServerCore
    }

    fn contribute(&self) -> Vec<Arc<dyn Tool>> {
        vec![
            Arc::new(spaces::ListSpacesTool::new(self.spaces.clone())),
            Arc::new(capabilities::CapabilitiesTool::new(
                self.config_path.clone(),
                self.credentials_path.clone(),
                self.effective_profile_id.clone(),
                self.effective_provider_kind.clone(),
            )),
            Arc::new(channels::ChannelSummaryTool::new(self.pool.clone())),
            Arc::new(channels::ChannelRolesTool::new(
                self.pool.clone(),
                self.channel_platforms.clone(),
            )),
        ]
    }
}

pub(crate) fn require_non_empty(value: Option<String>, key: &str) -> Result<String> {
    value
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Validation(format!("{key} is required")))
}

pub(crate) fn require_bool(value: Option<bool>, key: &str) -> Result<bool> {
    value.ok_or_else(|| AppError::Validation(format!("{key} must be a boolean")))
}
