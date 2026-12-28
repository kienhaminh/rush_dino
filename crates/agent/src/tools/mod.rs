pub mod app_guide;
mod arg_types;
pub mod background_process;
pub mod bash;
pub mod bot_search;
pub mod context_map;
pub mod file_edit;
pub mod file_read;
pub mod file_write;
pub mod generate_image;
pub mod git_remote;
pub mod glob_search;
pub mod grep_search;
pub mod group_chat;
pub mod manage_bots;
pub mod memory;
pub mod message_bot;
pub mod render_ui;
pub mod request_user_input;
pub mod routines;
pub mod runtime;
pub mod send_user;
pub mod skill_load;
pub mod skill_search;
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
    file_state::FileStateStore,
    skill_manager::SkillManager,
    system_broker::SharedSystemBroker,
    team_ops::BotAdmin,
    tool_registry::{Tool, ToolContributor, ToolSource},
};

use app_guide::AppGuideTool;
use bash::ShellExecTool;
use context_map::ContextMapTool;
use file_edit::FileEditTool;
use file_read::FileReadTool;
use file_write::FileWriteTool;
use generate_image::GenerateImageTool;
use git_remote::{GitRemoteTool, GithubTool};
use glob_search::GlobSearchTool;
use grep_search::GrepSearchTool;
use manage_bots::ManageBotsTool;
use memory::MemoryTool;
use message_bot::MessageBotTool;
use render_ui::RenderUiTool;
use request_user_input::RequestUserInputTool;
use routines::RoutinesTool;
use runtime::RuntimeTool;
use send_user::SendUserTool;
use skill_load::SkillLoadTool;
use skill_search::SkillSearchTool;
use update_plan::UpdatePlanTool;
use web_fetch::WebFetchTool;
use web_search::WebSearchTool;

/// Declares and constructs all built-in tools owned by `rushdino-agent`.
pub struct BuiltinToolContributor {
    pub channel_memory: Option<Arc<dyn crate::tool_registry::ChannelMemory>>,
    pub home_dir: PathBuf,
    pub pool: Arc<SqlitePool>,
    pub provider: Arc<Provider>,
    pub system_broker: SharedSystemBroker,
    pub agent_manager: Arc<AgentManager>,
    pub message_store: Arc<AgentMessageStore>,
    pub skills: Arc<SkillManager>,
    pub safety: Option<Arc<crate::safety::Safety>>,
    pub file_states: Arc<FileStateStore>,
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
            Arc::new(FileReadTool::new(
                self.home_dir.clone(),
                self.file_states.clone(),
            )),
            Arc::new(
                FileWriteTool::new(self.home_dir.clone(), self.file_states.clone())
                    .starting_in_work()
                    .allowing_absolute_paths()
                    .with_pool(self.pool.clone())
                    .with_activity(self.activity.clone()),
            ),
            Arc::new(
                FileEditTool::new(self.home_dir.clone(), self.file_states.clone())
                    .starting_in_work()
                    .allowing_absolute_paths()
                    .with_pool(self.pool.clone())
                    .with_activity(self.activity.clone()),
            ),
            Arc::new(GlobSearchTool::new(self.home_dir.clone()).starting_in_work()),
            Arc::new(GrepSearchTool::new(self.home_dir.clone()).starting_in_work()),
            Arc::new(
                ShellExecTool::new(
                    self.tool_timeout_secs,
                    self.system_broker.clone(),
                    self.home_dir.clone(),
                )
                .with_process_launcher(self.process_launcher.clone()),
            ),
            Arc::new(GitRemoteTool::new(self.home_dir.clone())),
            Arc::new(GithubTool::new(self.home_dir.clone())),
            Arc::new(RequestUserInputTool::new(self.system_broker.clone())),
            Arc::new(RuntimeTool::new(self.runtimes.clone())),
            Arc::new(
                SendUserTool::new(self.pool.clone())
                    .with_commit_notifier(self.commit_notifier.clone()),
            ),
            Arc::new(
                UpdatePlanTool::new(self.pool.clone())
                    .with_commit_notifier(self.commit_notifier.clone()),
            ),
            Arc::new(ContextMapTool::new(self.pool.clone())),
            Arc::new(bot_search::BotSearchTool {
                pool: self.pool.clone(),
            }),
            Arc::new(tasks::TasksTool {
                pool: self.pool.clone(),
                bots: self.agent_manager.clone(),
            }),
            Arc::new(MessageBotTool::new(
                self.message_store.clone(),
                self.agent_manager.clone(),
            )),
            Arc::new(RenderUiTool),
            Arc::new(AppGuideTool),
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
            Arc::new(memory::HistoryTool::new(
                self.pool.clone(),
                self.message_store.clone(),
                self.agent_manager.clone(),
            )),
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
                SkillSearchTool::new(self.skills.clone()).with_runtimes(self.runtimes.clone()),
            ),
            Arc::new(
                SkillLoadTool::new(self.skills.clone())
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

/// Deserializes a tri-state patch field (`None` = omitted, `Some(None)` = explicit `null`, `Some(Some(T))` = value).
fn deserialize_double_option<'de, T, D>(
    deserializer: D,
) -> std::result::Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[test]
fn yaml_matches_tool_arguments() {
    use crate::tool_catalog::check_schema;
    check_schema::<app_guide::AppGuideTool>();
    check_schema::<bash::ShellExecTool>();
    check_schema::<bot_search::BotSearchTool>();
    check_schema::<context_map::ContextMapTool>();
    check_schema::<file_edit::FileEditTool>();
    check_schema::<generate_image::GenerateImageTool>();
    check_schema::<git_remote::GitRemoteTool>();
    check_schema::<git_remote::GithubTool>();
    check_schema::<glob_search::GlobSearchTool>();
    check_schema::<grep_search::GrepSearchTool>();
    check_schema::<group_chat::GroupChatTool>();
    check_schema::<manage_bots::ManageBotsTool>();
    check_schema::<memory::MemoryTool>();
    check_schema::<memory::HistoryTool>();
    check_schema::<tasks::TasksTool>();
    check_schema::<message_bot::MessageBotTool>();
    check_schema::<file_read::FileReadTool>();
    check_schema::<render_ui::RenderUiTool>();
    check_schema::<request_user_input::RequestUserInputTool>();
    check_schema::<routines::RoutinesTool>();
    check_schema::<send_user::SendUserTool>();
    check_schema::<skill_load::SkillLoadTool>();
    check_schema::<skill_search::SkillSearchTool>();
    check_schema::<update_plan::UpdatePlanTool>();
    check_schema::<web_fetch::WebFetchTool>();
    check_schema::<web_search::WebSearchTool>();
    check_schema::<file_write::FileWriteTool>();
    let input = crate::tool_catalog::REQUEST_USER_INPUT
        .parameters
        .to_string();
    assert!(!input.contains("\"secret\""), "{input}");
}
