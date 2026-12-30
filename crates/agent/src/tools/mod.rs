mod arg_types;
pub mod background_process;
pub mod bash;
pub mod file_read;
pub mod generate_image;
pub mod group_chat;
pub mod manage_bots;
pub mod memory;
pub mod message_bot;
pub mod routines;
pub mod runtime;
pub(crate) mod send_attachments;
pub mod send_user;
pub mod skills;
pub mod tasks;
pub mod update_plan;
pub mod web_fetch;
pub mod web_search;

use std::{path::PathBuf, sync::Arc};

use rushdino_common::{service_usage::ServiceUsageStore, AppError, Result};
use rushdino_providers::Provider;
use serde::Deserialize;
use sqlx::SqlitePool;

use crate::{
    agent_manager::AgentManager,
    agent_message_store::AgentMessageStore,
    engine::background_processes::ProcessLauncher,
    skill_manager::SkillManager,
    system_broker::SharedSystemBroker,
    team_ops::BotAdmin,
    tool_registry::{Tool, ToolContributor, ToolSource},
};

use bash::ShellExecTool;
use file_read::FileReadTool;
use generate_image::GenerateImageTool;
use manage_bots::ManageBotsTool;
use memory::MemoryTool;
use message_bot::MessageBotTool;
use routines::RoutinesTool;
use runtime::RuntimeTool;
use send_user::SendUserTool;
use update_plan::UpdatePlanTool;
use web_fetch::WebFetchTool;
use web_search::WebSearchTool;

/// Declares and constructs all built-in tools owned by `rushdino-agent`.
pub struct BuiltinToolContributor {
    pub reads: Option<Arc<dyn crate::tool_registry::ConversationReads>>,
    pub channel_memory: Option<Arc<dyn crate::tool_registry::ChannelMemory>>,
    pub home_dir: PathBuf,
    pub pool: Arc<SqlitePool>,
    pub provider: Arc<Provider>,
    pub system_broker: SharedSystemBroker,
    pub agent_manager: Arc<AgentManager>,
    pub message_store: Arc<AgentMessageStore>,
    pub skills: Arc<SkillManager>,
    pub safety: Option<Arc<crate::safety::Safety>>,
    pub images: Arc<crate::images::ImageGenerator>,
    pub(crate) process_launcher: Arc<ProcessLauncher>,
    pub usage_store: Arc<ServiceUsageStore>,
    pub tinyfish_search_endpoint: String,
    pub tinyfish_api_key: Option<String>,
    pub allowed_external_hosts: Vec<String>,
    pub tool_timeout_secs: u64,
    pub pinned_instructions_max_chars: usize,
    pub commit_notifier: Arc<crate::ConversationCommitNotifier>,
    pub runtimes: Arc<crate::runtime_registry::RuntimeRegistry>,
    pub activity: Arc<crate::tool_activity::ToolActivityLog>,
}

impl ToolContributor for BuiltinToolContributor {
    fn source(&self) -> ToolSource {
        ToolSource::BuiltIn
    }

    fn contribute(&self) -> Vec<Arc<dyn Tool>> {
        vec![
            Arc::new(
                WebSearchTool::new(
                    self.tinyfish_search_endpoint.clone(),
                    self.tinyfish_api_key.clone(),
                )
                .with_allowed_hosts(self.allowed_external_hosts.clone())
                .with_usage_store(self.usage_store.clone()),
            ),
            Arc::new(
                WebFetchTool::new()
                    .with_provider(self.provider.clone())
                    .with_allowed_hosts(self.allowed_external_hosts.clone()),
            ),
            Arc::new(FileReadTool::new(self.home_dir.clone()).with_reads(self.reads.clone())),
            Arc::new(
                ShellExecTool::new(
                    self.tool_timeout_secs,
                    self.system_broker.clone(),
                    self.home_dir.clone(),
                )
                .with_process_launcher(self.process_launcher.clone()),
            ),
            Arc::new(RuntimeTool::new(self.runtimes.clone())),
            Arc::new(
                SendUserTool::new(self.pool.clone())
                    .with_home_dir(self.home_dir.clone())
                    .with_commit_notifier(self.commit_notifier.clone()),
            ),
            Arc::new(
                UpdatePlanTool::new(self.pool.clone())
                    .with_commit_notifier(self.commit_notifier.clone()),
            ),
            Arc::new(tasks::TasksTool {
                pool: self.pool.clone(),
                bots: self.agent_manager.clone(),
            }),
            Arc::new(MessageBotTool::new(
                self.message_store.clone(),
                self.agent_manager.clone(),
            )),
            Arc::new(ManageBotsTool::new(
                BotAdmin::new(
                    self.pool.clone(),
                    self.message_store.clone(),
                    self.agent_manager.clone(),
                )
                .with_capabilities(self.skills.clone(), Some(self.provider.clone())),
            )),
            Arc::new(group_chat::GroupChatTool::new(
                self.message_store.clone(),
                self.agent_manager.clone(),
            )),
            Arc::new(
                memory::HistoryTool::new(
                    self.pool.clone(),
                    self.message_store.clone(),
                    self.agent_manager.clone(),
                )
                .with_reads(self.reads.clone()),
            ),
            Arc::new(
                MemoryTool::new(self.pool.clone())
                    .with_channel(self.channel_memory.clone())
                    .with_pin_budget(self.pinned_instructions_max_chars),
            ),
            Arc::new({
                let tool = RoutinesTool::new(self.pool.clone(), self.agent_manager.clone())
                    .with_skills(self.skills.clone());
                if let Some(safety) = &self.safety {
                    tool.with_safety(safety.clone())
                } else {
                    tool
                }
            }),
            Arc::new(GenerateImageTool::new(self.images.clone())),
            Arc::new(
                skills::SkillsTool::new(self.skills.clone())
                    .with_pool(self.pool.clone())
                    .with_runtimes(self.runtimes.clone()),
            ),
        ]
    }
}

pub(crate) fn require_non_empty(value: Option<String>, key: &str) -> Result<String> {
    value
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Validation(format!("{key} is required")))
}

/// Deserializes a present JSON value strictly as `u64` (`null` fails), while `#[serde(default)]` leaves omitted fields as `None`.
fn deserialize_present_u64<'de, D>(deserializer: D) -> std::result::Result<Option<u64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    u64::deserialize(deserializer).map(Some)
}

#[test]
fn yaml_matches_tool_arguments() {
    use crate::tool_catalog::check_schema;
    check_schema::<bash::ShellExecTool>();
    check_schema::<generate_image::GenerateImageTool>();
    check_schema::<group_chat::GroupChatTool>();
    check_schema::<manage_bots::ManageBotsTool>();
    check_schema::<memory::MemoryTool>();
    check_schema::<memory::HistoryTool>();
    check_schema::<tasks::TasksTool>();
    check_schema::<message_bot::MessageBotTool>();
    check_schema::<file_read::FileReadTool>();
    check_schema::<routines::RoutinesTool>();
    check_schema::<send_user::SendUserTool>();
    check_schema::<update_plan::UpdatePlanTool>();
    check_schema::<web_fetch::WebFetchTool>();
    check_schema::<web_search::WebSearchTool>();
    check_schema::<skills::SkillsTool>();
}
