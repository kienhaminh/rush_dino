//! In-process backend tools that depend on server-owned modules (Spaces, channels, and
//! `LocalCliProbe`), injected into `AgentEngine` without looping back over HTTP.

use std::{path::PathBuf, sync::Arc};

use rushdino_agent::tool_registry::{Tool, ToolContributor, ToolSource};
use rushdino_common::{config::Provider, AppError, Result};

pub mod browser;
pub mod capabilities;
pub mod channel_history;
mod channel_profile;
mod channel_react;
mod channel_schedule;
mod channel_send;
pub mod channels;
mod context_source;
mod knowledge;
pub mod spaces;

/// Server-owned core tools exposed to Main and teammates.
pub struct ServerCoreToolContributor {
    pub pool: Arc<sqlx::SqlitePool>,
    pub channel_platforms: crate::channels::ChannelPlatformSlot,
    pub channel_outbox: Arc<tokio::sync::Notify>,
    pub config_path: PathBuf,
    pub credentials_path: PathBuf,
    /// Runtime home containing managed Space storage and bot-generated documents.
    pub data_dir: PathBuf,
    pub effective_profile_id: Option<String>,
    pub effective_provider_kind: Option<Provider>,
    /// The bots' browser, when `[browser]` lets bots use one.
    pub browser: Option<Arc<crate::browser::BrowserService>>,
}

impl ToolContributor for ServerCoreToolContributor {
    fn source(&self) -> ToolSource {
        ToolSource::ServerCore
    }

    fn contribute(&self) -> Vec<Arc<dyn Tool>> {
        let mut tools: Vec<Arc<dyn Tool>> = vec![
            Arc::new(knowledge::KnowledgeTool::new(
                crate::spaces::SpaceStore::new(self.pool.clone(), self.data_dir.clone()),
                self.pool.clone(),
            )),
            Arc::new(context_source::ContextSource(self.pool.clone())),
            Arc::new(spaces::SpaceTool::new(crate::spaces::SpaceStore::new(
                self.pool.clone(),
                self.data_dir.clone(),
            ))),
            Arc::new(capabilities::CapabilitiesTool::new(
                self.config_path.clone(),
                self.credentials_path.clone(),
                self.effective_profile_id.clone(),
                self.effective_provider_kind.clone(),
            )),
            Arc::new(channels::ChannelMemoryTool::new(
                self.pool.clone(),
                self.channel_platforms.clone(),
            )),
            Arc::new(channel_history::ChannelHistoryTool::new(self.pool.clone())),
            Arc::new(channel_schedule::ChannelScheduleTool::new(
                self.pool.clone(),
                self.channel_platforms.clone(),
                self.channel_outbox.clone(),
            )),
            Arc::new(channel_send::ChannelSendTool::new(
                self.pool.clone(),
                self.data_dir.clone(),
                self.channel_platforms.clone(),
                self.channel_outbox.clone(),
            )),
            Arc::new(channel_profile::ChannelProfileTool {
                pool: self.pool.clone(),
                home: self.data_dir.clone(),
                platforms: self.channel_platforms.clone(),
            }),
            Arc::new(channel_react::ChannelReactTool::new(
                self.pool.clone(),
                self.channel_platforms.clone(),
            )),
            Arc::new(channels::ChannelRolesTool::new(
                self.pool.clone(),
                self.channel_platforms.clone(),
            )),
        ];
        if let Some(browser) = self.browser.as_ref().filter(|browser| browser.enabled()) {
            tools.push(Arc::new(browser::BrowserTool::new(browser.clone())));
        }
        tools
    }
}

pub(crate) fn require_non_empty(value: Option<String>, key: &str) -> Result<String> {
    value
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Validation(format!("{key} is required")))
}
