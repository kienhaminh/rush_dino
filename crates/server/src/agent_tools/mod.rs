//! In-process backend tools that depend on server-owned modules (Spaces and channels), injected into `AgentEngine` without looping back over HTTP.

use std::{path::PathBuf, sync::Arc};

use rushdino_agent::tool_registry::{Tool, ToolContributor, ToolSource};
use rushdino_common::{AppError, Result};

pub mod browser;
pub mod channel_history;
mod channel_profile;
mod channel_react;
mod channel_schedule;
mod channel_send;
pub mod channels;
pub mod codex_request_guide;
mod context_source;
mod preview_render;
pub mod spaces;
pub mod video;
mod vision;

/// Server-owned core tools exposed to Main and teammates.
pub struct ServerCoreToolContributor {
    pub pool: Arc<sqlx::SqlitePool>,
    pub channel_platforms: crate::channels::ChannelPlatformSlot,
    pub channel_outbox: Arc<tokio::sync::Notify>,
    /// Runtime home containing managed Space storage and bot-generated documents.
    pub data_dir: PathBuf,
    /// The bots' browser, when `[browser]` lets bots use one.
    pub browser: Option<Arc<crate::browser::BrowserService>>,
    /// Audio transcription service backed by connected subscription/API providers.
    pub audio_transcriber: Option<Arc<crate::audio_transcribe::AudioTranscriptionService>>,
}

impl ToolContributor for ServerCoreToolContributor {
    fn source(&self) -> ToolSource {
        ToolSource::ServerCore
    }

    fn contribute(&self) -> Vec<Arc<dyn Tool>> {
        let mut tools: Vec<Arc<dyn Tool>> = vec![
            Arc::new(context_source::ContextSource {
                pool: self.pool.clone(),
                audio_transcriber: self.audio_transcriber.clone(),
            }),
            Arc::new(spaces::SpaceTool::new(crate::spaces::SpaceStore::new(
                self.pool.clone(),
                self.data_dir.clone(),
            ))),
            Arc::new(video::VideoTool::new(
                crate::spaces::SpaceStore::new(self.pool.clone(), self.data_dir.clone()),
                self.audio_transcriber.clone(),
            )),
            Arc::new(codex_request_guide::CodexRequestGuideTool),
            Arc::new(vision::ViewImage(self.data_dir.clone())),
            Arc::new(vision::RenderPreview(self.data_dir.clone())),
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

#[test]
fn yaml_matches_tool_arguments() {
    use rushdino_agent::tool_catalog::check_schema;
    check_schema::<browser::BrowserTool>();
    check_schema::<codex_request_guide::CodexRequestGuideTool>();
    check_schema::<channel_history::ChannelHistoryTool>();
    check_schema::<channels::ChannelMemoryTool>();
    check_schema::<channel_profile::ChannelProfileTool>();
    check_schema::<channel_react::ChannelReactTool>();
    check_schema::<channels::ChannelRolesTool>();
    check_schema::<channel_schedule::ChannelScheduleTool>();
    check_schema::<channel_send::ChannelSendTool>();
    check_schema::<context_source::ContextSource>();
    check_schema::<vision::RenderPreview>();
    check_schema::<spaces::SpaceTool>();
    check_schema::<video::VideoTool>();
    check_schema::<vision::ViewImage>();
}
