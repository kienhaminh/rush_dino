//! In-process backend tools that depend on server-owned modules (Spaces and channels), injected into `AgentEngine` without looping back over HTTP.

use std::{path::PathBuf, sync::Arc};

use rushdino_agent::tool_registry::{Tool, ToolContributor, ToolSource};
use rushdino_common::{AppError, Result};

mod artifact;
pub mod browser;
#[cfg(test)]
mod channel_history_tests;
mod channel_profile;
mod channel_send;
pub mod channels;
mod context_source;
mod file_ops;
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

    fn conversation_reads(
        &self,
    ) -> Option<Arc<dyn rushdino_agent::tool_registry::ConversationReads>> {
        Some(Arc::new(context_source::ContextSource {
            pool: self.pool.clone(),
            audio_transcriber: self.audio_transcriber.clone(),
            files: crate::spaces::SpaceStore::new(self.pool.clone(), self.data_dir.clone()),
        }))
    }

    fn channel_memory(&self) -> Option<Arc<dyn rushdino_agent::tool_registry::ChannelMemory>> {
        Some(Arc::new(channels::ChatMemory::new(
            self.pool.clone(),
            self.channel_platforms.clone(),
        )))
    }

    fn contribute(&self) -> Vec<Arc<dyn Tool>> {
        let files = crate::spaces::SpaceStore::new(self.pool.clone(), self.data_dir.clone());
        let mut tools: Vec<Arc<dyn Tool>> = vec![
            Arc::new(spaces::SpaceTool::new(files.clone())),
            Arc::new(spaces::DocumentsTool::new(files.clone())),
            Arc::new(spaces::CanvasTool::new(files.clone())),
            Arc::new(spaces::MusicTool::new(files)),
            Arc::new(video::VideoTool::new(
                self.pool.clone(),
                self.audio_transcriber.clone(),
            )),
            Arc::new(vision::ViewImage(self.data_dir.clone())),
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

    check_schema::<channel_profile::ChannelProfileTool>();
    check_schema::<channels::ChannelRolesTool>();
    check_schema::<channel_send::ChannelSendTool>();
    check_schema::<spaces::SpaceTool>();
    check_schema::<spaces::DocumentsTool>();
    check_schema::<spaces::CanvasTool>();
    check_schema::<spaces::MusicTool>();
    check_schema::<video::VideoTool>();
    check_schema::<vision::ViewImage>();
}

#[test]
fn task_projections_use_real_server_schemas() {
    fn check<T: rushdino_agent::TypedTool>() {
        let def = rushdino_providers::types::ToolDefinition {
            name: T::SPEC.name.into(),
            description: T::SPEC.description.into(),
            parameters: rushdino_agent::tool_catalog::parameters::<T>(),
        };
        if def.name == "space" {
            rushdino_agent::tasks::check_task_schema(def.clone(), true);
        }
        rushdino_agent::tasks::check_task_schema(def, false);
    }
    check::<video::VideoTool>();
    check::<spaces::SpaceTool>();
    check::<spaces::DocumentsTool>();
    check::<spaces::CanvasTool>();
    check::<spaces::MusicTool>();
}
