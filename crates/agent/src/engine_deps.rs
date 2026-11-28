use std::{
    path::PathBuf,
    sync::{Arc, Weak},
};

use rushdino_common::{jev::JevClient, service_usage::ServiceUsageStore, Result};
use rushdino_providers::Provider;
use sqlx::SqlitePool;

use crate::{
    agent_manager::AgentManager,
    agent_message_store::AgentMessageStore,
    agent_task_memory::AgentTaskMemory,
    conversation::ConversationManager,
    danger::Guard,
    engine::AgentConfig,
    memory::MemoryManager,
    runtime::AgentRuntime,
    skill_manager::SkillManager,
    system_broker::SharedSystemBroker,
    tool_registry::{SessionToolContext, Tool, ToolRegistry},
    tools::{
        agent_turn::AgentTurnCtx, background_process::BackgroundProcessTool, bash::ShellExecTool,
        file_edit::FileEditTool, file_read::FileReadTool, file_write::FileWriteTool,
        generate_image::GenerateImageTool, glob_search::GlobSearchTool,
        grep_search::GrepSearchTool, memory::MemoryTool, message_agent::MessageAgentTool,
        present_message::PresentMessageTool, request_user_input::RequestUserInputTool,
        send_message::SendUserTool, skill_load::SkillLoadTool, skill_search::SkillSearchTool,
        team_tasks::TeamTasksTool, web_fetch::WebFetchTool, web_search::WebSearchTool,
    },
    tracing::{ModelIdentity, SpanOpener, TraceStore},
};

/// All inputs required to build a set of agent engine dependencies.
pub struct EngineBuildInput {
    pub provider: Arc<Provider>,
    pub pool: Arc<SqlitePool>,
    pub home_dir: PathBuf,
    pub brave_api_key: Option<String>,
    pub brave_search_endpoint: String,
    /// Hosts `web_search` may reach even when they resolve to private addresses.
    pub allowed_external_hosts: Vec<String>,
    pub gemini_api_key: Option<String>,
    pub config: AgentConfig,
    pub runtime: Arc<AgentRuntime>,
    pub system_broker: SharedSystemBroker,
    pub jev: Option<Arc<JevClient>>,
    pub review_jev: Option<Arc<JevClient>>,
    pub tracing_config: rushdino_common::config::TracingConfig,
    pub trace_secrets: Vec<String>,
    pub safety: Arc<crate::safety::Safety>,
    pub capabilities: rushdino_common::config::CapabilitiesConfig,
    pub background: Option<Arc<dyn crate::background_model::BackgroundProviderSource>>,
    /// The server's background processes; they outlive the engine (ADR 0060).
    pub background_processes: Arc<crate::background_processes::BackgroundProcesses>,
    /// Additional in-process tools supplied by the server crate (e.g. `list_spaces`, `capabilities`).
    pub extra_tools: Vec<Arc<dyn Tool>>,
}

pub struct EngineDeps {
    pub pool: Arc<SqlitePool>,
    pub conversation: Arc<ConversationManager>,
    pub tool_registry: Arc<ToolRegistry>,
    pub memory: Arc<MemoryManager>,
    pub skill_manager: Arc<SkillManager>,
    pub agent_manager: Arc<AgentManager>,
    pub task_memory: Arc<AgentTaskMemory>,
    pub message_store: Arc<AgentMessageStore>,
    pub session_ctx: Arc<SessionToolContext>,
    pub home_dir: std::path::PathBuf,
    pub message_notify: Arc<tokio::sync::Notify>,
    pub tracer: Arc<TraceStore>,
    pub spans: SpanOpener,
    pub turn_ctx: AgentTurnCtx,
    pub images: Arc<crate::images::ImageGenerator>,
    pub(crate) process_launcher: Arc<crate::engine_background_processes::ProcessLauncher>,
}

pub fn build_engine_deps(
    input: EngineBuildInput,
    trace_identity: ModelIdentity,
) -> Result<EngineDeps> {
    let EngineBuildInput {
        provider,
        pool,
        home_dir,
        brave_api_key,
        brave_search_endpoint,
        allowed_external_hosts,
        gemini_api_key,
        config,
        runtime,
        system_broker,
        jev,
        review_jev,
        tracing_config,
        trace_secrets,
        safety,
        capabilities,
        background: _,
        background_processes,
        extra_tools,
    } = input;
    let usage_store = Arc::new(ServiceUsageStore::new(pool.clone()));
    let jev = jev.map(|client| Arc::new((*client).clone().with_usage_store(usage_store.clone())));
    let tool_metrics = Arc::new(crate::tool_call_metrics::ToolCallMetricsStore::new(
        pool.clone(),
        jev.clone().filter(|_| config.tool_evaluation),
        trace_secrets.clone(),
    ));
    let guard = Guard::new_with_switches(
        system_broker.clone(),
        jev.clone(),
        trace_secrets.clone(),
        home_dir.clone(),
        crate::seatbelt::shell_fence().is_some(),
        Some(Arc::new(crate::approval_review::Reviewer::new(
            review_jev,
            trace_secrets.clone(),
            pool.as_ref().clone(),
        ))),
        runtime.permission_policy_handle(),
        runtime.sandbox_handle(),
    );
    let tracer = TraceStore::new(
        pool.clone(),
        trace_secrets,
        tracing_config.max_excerpt_bytes,
        tracing_config.channel_capacity,
    );
    let spans = SpanOpener::new(tracer.clone(), trace_identity);
    let memory = Arc::new(MemoryManager::new(home_dir.clone()));
    let skills = Arc::new(
        SkillManager::new(home_dir.join("skills")).with_disabled(capabilities.disabled_skills),
    );
    let task_memory = Arc::new(AgentTaskMemory::new(home_dir.clone()));
    let message_notify = runtime.inbox_notify();
    let message_store = Arc::new(AgentMessageStore::with_notify(
        pool.clone(),
        message_notify.clone(),
    ));

    let agent_manager = Arc::new(AgentManager::with_pool(
        pool.clone(),
        home_dir.join("agents"),
    ));

    let conversation = Arc::new(ConversationManager::new(pool.clone()));

    // Clone all variables needed inside Arc::new_cyclic closures before they
    // capture them. The closures are SYNC so all construction inside must be sync.
    let home_c = home_dir.clone();
    let brave_c = brave_api_key.clone();
    let system_broker_c = system_broker.clone();
    let usage_c = usage_store.clone();
    let pool_c = pool.clone();
    let tool_timeout = config.tool_timeout_secs;
    let images = Arc::new(
        crate::images::ImageGenerator::new(gemini_api_key, home_dir.join("documents/images"))
            .with_image_broker(system_broker.clone())
            .with_usage_store(usage_c.clone()),
    );
    let process_launcher = Arc::new(crate::engine_background_processes::ProcessLauncher {
        processes: background_processes,
        guard: guard.clone(),
        broker: system_broker.clone(),
        home: home_dir.clone(),
        safety,
    });

    let file_states = Arc::new(crate::file_state::FileStateStore::default());
    let message_store_c = message_store.clone();
    let agent_manager_c = agent_manager.clone();
    let memory_c = memory.clone();
    let jev_c = jev.clone();
    let images_c = images.clone();
    let launcher_c = process_launcher.clone();
    let registry = Arc::new_cyclic(|_| {
        let shell_exec = ShellExecTool::new(
            tool_timeout,
            system_broker_c.clone(),
            home_c.clone(),
            guard.clone(),
        );

        let r = ToolRegistry::new();
        // Build WebSearchTool.
        let web_search = WebSearchTool::new(brave_search_endpoint.clone(), brave_c)
            .with_allowed_hosts(allowed_external_hosts.clone())
            .with_usage_store(usage_c.clone());
        r.set_guard(guard.clone());
        r.register(web_search);
        r.register(FileReadTool::new(home_c.clone(), file_states.clone()));
        r.register(FileWriteTool::new(home_c.clone(), file_states.clone()).with_guard(guard.clone()));
        r.register(FileEditTool::new(home_c.clone(), file_states.clone()).with_guard(guard.clone()));
        r.register(GlobSearchTool::new(home_c.clone()));
        r.register(GrepSearchTool::new(home_c.clone()));
        r.register(shell_exec);
        r.register(PresentMessageTool::new());
        r.register(RequestUserInputTool::new(system_broker_c.clone()));
        r.register(SendUserTool::new(pool_c.clone()));
        r.register(MessageAgentTool::new(
            message_store_c.clone(),
            agent_manager_c.clone(),
        ));
        r.register(TeamTasksTool::new(
            pool_c.clone(),
            message_store_c,
            agent_manager_c,
        ));
        r.register(MemoryTool::new(
            memory_c,
            pool_c,
            jev_c,
            message_store.clone(),
            agent_manager.clone(),
        ));
        r.register(BackgroundProcessTool::new(launcher_c));
        r.register(GenerateImageTool::new(images_c));
        r.register(SkillSearchTool::new(skills.clone()));
        r.register(SkillLoadTool::new(skills.clone()));
        r
    });

    // Build WebFetchTool, attaching the provider.
    let web_fetch = WebFetchTool::new()
        .with_provider(provider.clone())
        .with_allowed_hosts(allowed_external_hosts);
    registry.register(web_fetch);
    for tool in extra_tools {
        registry.insert(tool);
    }

    let mut turn_out = None;
    let session_ctx = Arc::new_cyclic(|weak: &Weak<SessionToolContext>| {
        let turn_ctx = AgentTurnCtx {
            agent_manager: agent_manager.clone(),
            conversation: conversation.clone(),
            provider: provider.clone(),
            registry: Arc::downgrade(&registry),
            session_ctx: weak.clone(),
            memory: memory.clone(),
            skill_manager: skills.clone(),
            config: config.clone(),
            spans: spans.clone(),
        };
        turn_out = Some(turn_ctx);
        registry.set_disabled(capabilities.disabled_tools);
        SessionToolContext::with_external(registry.enabled_tools(), registry.clone())
            .with_tool_metrics(tool_metrics.clone())
    });
    Ok(EngineDeps {
        pool: pool.clone(),
        conversation,
        tool_registry: registry,
        memory,
        skill_manager: skills,
        agent_manager,
        message_store,
        task_memory,
        session_ctx,
        home_dir,
        message_notify,
        tracer,
        spans,
        turn_ctx: turn_out.expect("session context built"),
        images,
        process_launcher,
    })
}
