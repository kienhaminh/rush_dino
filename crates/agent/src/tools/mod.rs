mod arg_types;
pub mod background_process;
pub mod bash;
pub mod channel_delivery;
mod cli_intent;
pub mod computer;
pub mod context_handoff;
pub mod file_edit;
pub mod file_read;
pub mod file_write;
pub mod follow_up;
pub mod generate_image;
pub mod git_remote;
pub mod glob_search;
pub mod grep_search;
pub mod group_chat;
pub mod manage_bots;
pub mod memory;
pub mod message_agent;
pub mod request_user_input;
pub mod routines;
pub mod send_message;
pub mod skill_load;
pub mod skill_search;
pub mod team_tasks;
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

use background_process::BackgroundProcessTool;
use bash::ShellExecTool;
use channel_delivery::ChannelDeliveryTool;
use context_handoff::{ContextHandoffReadTool, ContextHandoffTool};
use file_edit::FileEditTool;
use file_read::FileReadTool;
use file_write::FileWriteTool;
use generate_image::GenerateImageTool;
use git_remote::{GitRemoteTool, GithubTool};
use glob_search::GlobSearchTool;
use grep_search::GrepSearchTool;
use manage_bots::ManageBotsTool;
use memory::MemoryTool;
use message_agent::MessageAgentTool;
use request_user_input::RequestUserInputTool;
use routines::RoutinesTool;
use send_message::SendUserTool;
use skill_load::SkillLoadTool;
use skill_search::SkillSearchTool;
use team_tasks::TeamTasksTool;
use update_plan::UpdatePlanTool;
use web_fetch::WebFetchTool;
use web_search::WebSearchTool;

/// Declares and constructs all built-in tools owned by `rushdino-agent`.
pub struct BuiltinToolContributor {
    pub home_dir: PathBuf,
    pub pool: Arc<SqlitePool>,
    pub provider: Arc<Provider>,
    pub system_broker: SharedSystemBroker,
    pub agent_manager: Arc<AgentManager>,
    pub message_store: Arc<AgentMessageStore>,
    pub skills: Arc<SkillManager>,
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
            Arc::new(
                FileReadTool::new(self.home_dir.clone(), self.file_states.clone())
                    .with_operator(self.system_broker.clone())
                    .with_client_fs(self.system_broker.clone()),
            ),
            Arc::new(
                FileWriteTool::new(self.home_dir.clone(), self.file_states.clone())
                    .starting_in_work()
                    .with_pool(self.pool.clone())
                    .with_client_fs(self.system_broker.clone()),
            ),
            Arc::new(
                FileEditTool::new(self.home_dir.clone(), self.file_states.clone())
                    .starting_in_work()
                    .with_pool(self.pool.clone())
                    .with_client_fs(self.system_broker.clone()),
            ),
            Arc::new(
                GlobSearchTool::new(self.home_dir.clone())
                    .starting_in_work()
                    .with_client_fs(self.system_broker.clone()),
            ),
            Arc::new(
                GrepSearchTool::new(self.home_dir.clone())
                    .starting_in_work()
                    .with_client_fs(self.system_broker.clone()),
            ),
            Arc::new(
                ShellExecTool::new(
                    self.tool_timeout_secs,
                    self.system_broker.clone(),
                    self.home_dir.clone(),
                )
                .with_operator(self.system_broker.clone())
                .with_process_launcher(self.process_launcher.clone()),
            ),
            Arc::new(GitRemoteTool::new(self.home_dir.clone())),
            Arc::new(GithubTool::new(self.home_dir.clone())),
            Arc::new(RequestUserInputTool::new(self.system_broker.clone())),
            Arc::new(
                SendUserTool::new(self.pool.clone())
                    .with_commit_notifier(self.commit_notifier.clone()),
            ),
            Arc::new(
                UpdatePlanTool::new(self.pool.clone())
                    .with_commit_notifier(self.commit_notifier.clone()),
            ),
            Arc::new(ChannelDeliveryTool::new(self.pool.clone())),
            Arc::new(ContextHandoffTool::new(
                self.pool.clone(),
                self.agent_manager.clone(),
            )),
            Arc::new(ContextHandoffReadTool::new(self.pool.clone())),
            Arc::new(MessageAgentTool::new(
                self.message_store.clone(),
                self.agent_manager.clone(),
            )),
            Arc::new(TeamTasksTool::new(
                self.pool.clone(),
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
                MemoryTool::new(
                    self.pool.clone(),
                    self.message_store.clone(),
                    self.agent_manager.clone(),
                )
                .with_pin_budget(self.pinned_instructions_max_chars),
            ),
            Arc::new(RoutinesTool::new(
                self.pool.clone(),
                self.agent_manager.clone(),
            )),
            Arc::new(follow_up::FollowUpTool(self.pool.as_ref().clone())),
            Arc::new(BackgroundProcessTool::new(self.process_launcher.clone())),
            Arc::new(GenerateImageTool::new(self.images.clone())),
            Arc::new(SkillSearchTool::new(self.skills.clone())),
            Arc::new(SkillLoadTool::new(self.skills.clone()).with_pool(self.pool.clone())),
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

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use crate::tool_contract::schema_for_type;

    use super::{
        background_process::BackgroundProcessArgs, bash::ShellExecArgs,
        channel_delivery::ChannelDeliveryArgs, file_edit::FileEditArgs, file_read::FileReadArgs,
        file_write::FileWriteArgs, generate_image::GenerateImageArgs, glob_search::GlobSearchArgs,
        grep_search::GrepSearchArgs, manage_bots::ManageBotsArgs, memory::MemoryArgs,
        message_agent::MessageAgentArgs, request_user_input::RequestUserInputArgs,
        routines::RoutinesArgs, send_message::SendUserArgs, skill_load::SkillLoadArgs,
        skill_search::SkillSearchArgs, team_tasks::TeamTasksArgs, update_plan::UpdatePlanArgs,
        web_fetch::WebFetchArgs, web_search::WebSearchArgs,
    };

    fn assert_clean_object_schema(name: &str, schema: &Value) {
        assert_eq!(schema["type"], "object", "{name}: expected object schema");
        let serialized = serde_json::to_string(schema).expect("serialize schema");
        for forbidden in ["\"$schema\"", "\"$defs\"", "\"definitions\"", "\"$ref\""] {
            assert!(
                !serialized.contains(forbidden),
                "{name}: unexpected {forbidden} in normalized schema: {serialized}"
            );
        }
    }

    #[test]
    fn builtin_tool_schemas_are_normalized() {
        let schemas = [
            ("read", schema_for_type::<FileReadArgs>()),
            ("write", schema_for_type::<FileWriteArgs>()),
            ("edit", schema_for_type::<FileEditArgs>()),
            ("glob", schema_for_type::<GlobSearchArgs>()),
            ("grep", schema_for_type::<GrepSearchArgs>()),
            ("bash", schema_for_type::<ShellExecArgs>()),
            (
                "background_process",
                schema_for_type::<BackgroundProcessArgs>(),
            ),
            ("generate_image", schema_for_type::<GenerateImageArgs>()),
            (
                "git_remote",
                schema_for_type::<super::git_remote::GitRemoteArgs>(),
            ),
            ("github", schema_for_type::<super::git_remote::GithubArgs>()),
            ("web_fetch", schema_for_type::<WebFetchArgs>()),
            ("web_search", schema_for_type::<WebSearchArgs>()),
            ("skill_load", schema_for_type::<SkillLoadArgs>()),
            ("skill_search", schema_for_type::<SkillSearchArgs>()),
            ("send_user", schema_for_type::<SendUserArgs>()),
            ("channel_delivery", schema_for_type::<ChannelDeliveryArgs>()),
            (
                "request_user_input",
                schema_for_type::<RequestUserInputArgs>(),
            ),
            ("message_agent", schema_for_type::<MessageAgentArgs>()),
            ("memory", schema_for_type::<MemoryArgs>()),
            ("routines", schema_for_type::<RoutinesArgs>()),
            (
                "follow_up",
                schema_for_type::<super::follow_up::FollowUpArgs>(),
            ),
            ("team_tasks", schema_for_type::<TeamTasksArgs>()),
            ("manage_bots", schema_for_type::<ManageBotsArgs>()),
            (
                "group_chat",
                schema_for_type::<super::group_chat::GroupChatArgs>(),
            ),
            ("update_plan", schema_for_type::<UpdatePlanArgs>()),
        ];

        for (name, schema) in &schemas {
            assert_clean_object_schema(name, schema);
        }

        // Regression check: `request_user_input` must never expose `secret` in its schema.
        let rui_json = schema_for_type::<RequestUserInputArgs>().to_string();
        assert!(!rui_json.contains("\"secret\""), "{rui_json}");
    }
}
