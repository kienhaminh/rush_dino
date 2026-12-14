pub mod action_origin;
mod action_review;
mod agent_loops;
pub mod agent_manager;
pub mod agent_message_store;
mod agent_progress;
pub mod agent_task_memory;
pub mod background_model;
mod background_process_output;
pub mod background_processes;
mod background_scope;
mod board_work;
pub mod bot_greeting;
mod bot_identity;
mod bot_messages;
mod bot_self;
mod bot_tasks;
pub mod boundary_review;
pub mod caller;
mod channel_discussion;
mod channel_memory;
pub mod channel_receipt;
pub mod channel_turn;
pub mod checkpoint;
pub mod client_gateway;
pub mod cloud_executor;
mod command_output;
mod compaction;
mod context;
pub mod conversation;
mod conversation_completion;
mod conversation_mapper;
mod conversation_storage;
pub mod conversation_updates;
pub mod dreaming;
pub mod engine;
pub mod event_triggers;
mod heartbeat;
pub mod process_wake;
pub use engine::background_processes as engine_background_processes;
pub use engine::bootstrap as engine_bootstrap;
pub use engine::deps as engine_deps;
mod idle_compaction;
pub use idle_compaction::ContextMeasurement;
pub mod context_handoff;
pub mod context_policy;
mod file_edit_ops;
mod file_search;
pub mod file_state;
pub mod fresh_bootstrap;
mod group_work;
pub mod groups;
pub mod harness;
pub mod images;
mod inbox_dispatcher;
pub mod input_validation;
pub mod jev;
pub(crate) mod mcp_bridge;
pub mod memory;
pub mod memory_import;
#[cfg(test)]
mod memory_index_tests;
pub mod memory_scope;
pub mod mission_folders;
mod model_choice;
pub mod observations;
mod operator_chat;
mod operator_intent;
pub mod pinned_instructions;
mod prompt_cache;
pub mod react_loop;
mod react_loop_guard;
pub mod recall;
pub mod reply_surface;
pub mod repo_context;
mod run_recovery;
pub mod runtime;
pub mod runtime_context;
pub mod runtime_registry;
pub mod safety;
pub mod sandbox;
pub mod sessions;
mod shell_guard_lift;
pub mod shell_runner;
mod skill_manager;
mod source_reads;
mod steering;
pub mod system_broker;
pub mod system_prompt;
pub mod task_waits;
pub mod team_board;
pub mod team_hierarchy;
pub mod team_inbox;
pub mod team_ops;
pub mod tool_activity;
pub mod tool_call_metrics;
pub mod tool_catalog;
pub mod tool_contract;
mod tool_orchestrator;
pub mod tool_registry;
mod tool_router;
mod tool_search;
pub mod tools;
pub use tools::computer::ClientTask;
pub mod tracing;
mod usage_accounting;
mod usage_metrics_store;
pub mod user_input;
mod web_page;
mod web_search_client;

pub use agent_loops::{
    AgentLoop, AgentLoopRun, AgentLoopStore, CreateAgentLoopInput, UpdateAgentLoopInput,
};
pub use agent_manager::{
    validate_avatar, AgentManager, AgentTemplate, BotAvatarSpec, BOT_AVATAR_COLORS,
    BOT_AVATAR_EXPRESSIONS, BOT_AVATAR_SHAPES,
};
pub use agent_message_store::{AgentMessage, AgentMessageState, AgentMessageStore};
pub use agent_progress::{
    derive_agent_statuses, humanize_agent_name, AgentActivity, AgentLiveStatus, AgentMood,
    AgentOutcome,
};
pub use background_scope::BackgroundKind;
pub use bot_tasks::{
    BotTask, BotTaskNote, BotTaskPriority, BotTaskStatus, BotTaskStore, CreateBotTaskInput,
    TurnTaskOutcome, UpdateBotTaskInput,
};
pub use client_gateway::{
    build_client_tools, ClientGateway, ConnectedDeviceRegistry, DeviceDescriptor, RemoteClientTool,
    SharedClientGateway,
};
pub use conversation_updates::ConversationCommitNotifier;
pub use engine::assistant_runs::{AtomicRunAdmission, RunStart};
pub use engine::background::list_background_actions_in;
pub use engine::{AgentConfig, AgentEngine, AssistantRunOutput, ChannelTurnInput};
pub use event_triggers::{
    CreateEventTriggerInput, EventTrigger, EventTriggerDelivery, EventTriggerStore,
    FireEventTriggerInput, FireEventTriggerOutcome, UpdateEventTriggerInput,
};
pub use harness::AgentHarness;
pub use runtime::{
    AbortRunOutcome, AgentRuntime, RunDetail, RunEventRecord, RunKind, RunListFilter,
    RunOriginMetadata, RunPolicySnapshot, RunSnapshot, RunState,
};
pub use runtime_context::{RootChat, ToolExecutionContext};
pub use runtime_registry::{RuntimeDescriptor, RuntimeKind, RuntimeRegistry, CLOUD_RUNTIME_ID};
pub use safety::{Safety, SpendBudgetStatus};
pub use skill_manager::{Skill, SkillManager};
pub use system_broker::{
    ImageGenerator, InputFieldCondition, InputFieldOption, InputFieldSpec, InputFieldType,
    InputFormSection, InputRequest, InputRequestKind, InputRequestPayload, InputRequestResult,
    InputRequestSpec, InputRequestStatus, SharedImageGenerator, SharedShellExecutor,
    SharedSystemBroker, SharedUserInputBroker, ShellExecRequest, ShellExecResult, ShellExecutor,
    ShellLaunch, SystemBroker, UserInputBroker,
};
pub use tool_contract::{
    snake_case_keys, ActionScope, ExecutionTarget, IntoToolOutput, JsonOutput, Tool, ToolCategory,
    ToolContext, ToolInvocation, ToolMetadata, ToolSource, TypedTool,
};
pub use tool_registry::{ToolContributor, ToolRegistry};
pub use usage_metrics_store::{UsageMetricSnapshot, UsageMetricsStore};

pub use team_ops::{
    assign_work, create_agent, default_temperament, list_teammates, persist_teammate,
    persist_teammate_async, teammate_is_data_capable, AssignWorkInput, AssignmentRecord,
    PersistTeammateInput, DEFAULT_TEMPERAMENTS, OPERATOR_ID,
};
