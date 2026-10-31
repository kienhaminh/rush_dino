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
    cron_manager::CronManager,
    danger::Guard,
    engine::AgentConfig,
    knowledge_graph::KnowledgeGraphAccess,
    memory::MemoryManager,
    runtime::AgentRuntime,
    skill_manager::SkillManager,
    system_broker::SharedSystemBroker,
    tool_registry::{SessionToolContext, ToolRegistry},
    tools::{
        agent_delete::AgentDeleteTool,
        agent_inbox::AgentInboxTool,
        agent_team::AgentTeamTool,
        agent_turn::AgentTurnCtx,
        bash::ShellExecTool,
        coding_agent::CodingAgentTool,
        command::{CommandTaskGate, CommandTool},
        conversation_history::ConversationHistoryTool,
        cron_tools::{cron_list_tool, cron_manage_tool},
        danger_gate::DangerGate,
        delegate_to_agent::DelegateToAgentTool,
        file_edit::FileEditTool,
        file_read::FileReadTool,
        file_write::FileWriteTool,
        glob_search::GlobSearchTool,
        grep_search::GrepSearchTool,
        image::ImageTool,
        knowledge_graph::KnowledgeGraphTool,
        library_guard::LibraryGuard,
        library_search::LibrarySearchTool,
        memory_search::MemorySearchTool,
        memory_write::MemoryWriteTool,
        present_message::PresentMessageTool,
        request_user_input::RequestUserInputTool,
        session_tools::{SessionManageTool, SessionSendTool},
        skill_load::SkillLoadTool,
        skill_search::SkillSearchTool,
        spawn_agent::SpawnAgentTool,
        spec::SpecTool,
        studio::StudioTool,
        studio_action::StudioActionTool,
        task::TaskTool,
        web_fetch::WebFetchTool,
        web_search::WebSearchTool,
        workflow::WorkflowTool,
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
    pub knowledge_graph: Option<Arc<dyn KnowledgeGraphAccess>>,
    pub jev: Option<Arc<JevClient>>,
    pub broadcast_tx: tokio::sync::broadcast::Sender<serde_json::Value>,
    pub tracing_config: rushdino_common::config::TracingConfig,
    pub trace_secrets: Vec<String>,
    pub safety: Arc<crate::safety::Safety>,
    pub capabilities: rushdino_common::config::CapabilitiesConfig,
    pub background: Option<Arc<dyn crate::background_model::BackgroundProviderSource>>,
}

pub struct EngineDeps {
    pub pool: Arc<SqlitePool>,
    pub conversation: Arc<ConversationManager>,
    pub tool_registry: Arc<ToolRegistry>,
    pub memory: Arc<MemoryManager>,
    pub skill_manager: Arc<SkillManager>,
    pub agent_manager: Arc<AgentManager>,
    pub cron_manager: Arc<CronManager>,
    pub workflow_broker: SharedSystemBroker,
    pub task_memory: Arc<AgentTaskMemory>,
    pub message_store: Arc<AgentMessageStore>,
    pub session_ctx: Arc<SessionToolContext>,
    pub home_dir: std::path::PathBuf,
    pub broadcast_tx: tokio::sync::broadcast::Sender<serde_json::Value>,
    pub message_notify: Arc<tokio::sync::Notify>,
    pub epochs: Arc<crate::epoch::EpochStore>,
    pub tracer: Arc<TraceStore>,
    pub spans: SpanOpener,
    pub turn_ctx: AgentTurnCtx,
    pub project_team: Arc<crate::project_team::ProjectTeam>,
    pub project_requests: Arc<crate::project_requests::ProjectRequests>,
    pub studio_actions: Arc<crate::studios::actions::StudioActionGate>,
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
        knowledge_graph,
        jev,
        broadcast_tx,
        tracing_config,
        trace_secrets,
        safety,
        capabilities,
        background: _,
    } = input;
    let usage_store = Arc::new(ServiceUsageStore::new(pool.clone()));
    let jev = jev.map(|client| Arc::new((*client).clone().with_usage_store(usage_store.clone())));
    let epochs = Arc::new(crate::epoch::EpochStore::new(pool.clone()));
    let tool_metrics = Arc::new(crate::tool_call_metrics::ToolCallMetricsStore::new(
        pool.clone(),
        jev.clone().filter(|_| config.tool_evaluation),
        trace_secrets.clone(),
    ));
    let guard = Guard::new(
        system_broker.clone(),
        jev.clone(),
        trace_secrets.clone(),
        home_dir.clone(),
        crate::seatbelt::available(),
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
    let cron_manager = Arc::new(CronManager::new(pool.clone()));
    let studio_actions = Arc::new(crate::studios::actions::StudioActionGate::default());
    let studio_actions_c = studio_actions.clone();
    let task_memory = Arc::new(AgentTaskMemory::new(home_dir.clone()));
    let message_notify = runtime.inbox_notify();
    let message_store = Arc::new(AgentMessageStore::with_notify(
        pool.clone(),
        message_notify.clone(),
    ));

    let agent_manager = Arc::new(AgentManager::new(home_dir.join("agents")));

    // ConversationManager is constructed before the cyclic closure because
    // DelegateToAgentTool needs it to create isolated sub-conversations.
    let conversation = Arc::new(ConversationManager::new(pool.clone()));
    let project_team = Arc::new(crate::project_team::ProjectTeam::new(
        pool.clone(),
        agent_manager.clone(),
    ));
    let project_requests = Arc::new(crate::project_requests::ProjectRequests {
        pool: pool.clone(),
        pinned_instructions_max_chars: config.pinned_instructions_max_chars,
        team: project_team.clone(),
        runtime,
        conversation: conversation.clone(),
        notify: message_notify.clone(),
        broadcast: broadcast_tx.clone(),
        provider: provider.label().to_owned(),
        model: provider.model().to_owned(),
        model_selection: config.model_selection,
        agents: agent_manager.clone(),
        safety: safety.clone(),
        jev: jev.clone(),
    });

    // Clone all variables needed inside Arc::new_cyclic closures before they
    // capture them. The closures are SYNC so all construction inside must be sync.
    let agent_manager_c2 = agent_manager.clone();
    let memory_c = memory.clone();
    let home_c = home_dir.clone();
    let brave_c = brave_api_key.clone();
    let system_broker_c = system_broker.clone();
    let graph_c = knowledge_graph.clone();
    let jev_c = jev.clone();
    let usage_c = usage_store.clone();
    let pool_c = pool.clone();
    let library = Arc::new(crate::library::Library::new(
        (*pool).clone(),
        home_dir.clone(),
        jev.clone(),
    ));
    let tool_timeout = config.tool_timeout_secs;
    let declined_question_hours = config.declined_question_hours;

    // First Arc::new_cyclic builds the ToolRegistry. DelegateToAgentTool is
    // NOT registered here because it also needs Weak<SessionToolContext>, which
    // is only available in the second Arc::new_cyclic below. It is registered
    // there alongside SessionSendTool.
    let registry = Arc::new_cyclic(|weak_registry| {
        let shell_exec = DangerGate::wrap(
            ShellExecTool::new(
                tool_timeout,
                system_broker_c.clone(),
                home_c.clone(),
                library.clone(),
            ),
            guard.clone(),
        );

        let r = ToolRegistry::new();
        // Build WebSearchTool.
        let web_search = WebSearchTool::new(brave_search_endpoint.clone(), brave_c)
            .with_allowed_hosts(allowed_external_hosts.clone())
            .with_usage_store(usage_c.clone());
        r.register(web_search);
        r.register(
            ImageTool::new(gemini_api_key, home_c.join("documents/images"))
                .with_image_broker(system_broker_c.clone())
                .with_usage_store(usage_c.clone()),
        );
        let broker = &system_broker_c;
        r.register(CommandTaskGate::wrap(
            LibraryGuard::wrap(
                FileReadTool::new(home_c.clone()),
                library.clone(),
                home_c.clone(),
            ),
            broker.clone(),
        ));
        r.register(CommandTaskGate::wrap(
            LibraryGuard::wrap(
                FileWriteTool::new(home_c.clone()),
                library.clone(),
                home_c.clone(),
            ),
            broker.clone(),
        ));
        r.register(CommandTaskGate::wrap(
            LibraryGuard::wrap(
                FileEditTool::new(home_c.clone()),
                library.clone(),
                home_c.clone(),
            ),
            broker.clone(),
        ));
        r.register(CommandTaskGate::wrap(
            LibraryGuard::wrap(
                GlobSearchTool::new(home_c.clone()),
                library.clone(),
                home_c.clone(),
            ),
            broker.clone(),
        ));
        r.register(CommandTaskGate::wrap(
            LibraryGuard::wrap(
                GrepSearchTool::new(home_c.clone()),
                library.clone(),
                home_c.clone(),
            ),
            broker.clone(),
        ));
        r.register(shell_exec);
        r.register(PresentMessageTool::with_pool(pool_c.clone()));
        r.register(RequestUserInputTool::new(system_broker_c.clone()));
        r.register(LibrarySearchTool::new(library.clone()));
        r.register(SkillSearchTool::new(skills.clone()));
        r.register(SkillLoadTool::new(skills.clone()));
        r.register(SpecTool::new(Arc::new(crate::specs::SpecStore::new(
            (*pool_c).clone(),
            home_c.clone(),
        ))));
        r.register(
            crate::tools::ask_main::AskMainTool::new(
                pool_c.clone(),
                jev_c.clone(),
                system_broker_c.clone(),
            )
            .declined_for(declined_question_hours),
        );
        r.register(StudioTool::new(crate::studios::StudioStore::new(
            (*pool_c).clone(),
            home_c.clone(),
        )));
        r.register(StudioActionTool::new(
            crate::studios::StudioStore::new((*pool_c).clone(), home_c.clone()),
            studio_actions_c,
        ));
        r.register(MemorySearchTool::new(
            memory_c.clone(),
            crate::observations::ObservationStore::new(pool_c.clone()),
            jev_c,
        ));
        r.register(MemoryWriteTool::new(memory_c, graph_c.clone()));
        r.register(WorkflowTool::new(system_broker_c.clone()));
        r.register(TaskTool::new(system_broker_c.clone()));
        r.register(CodingAgentTool::new(guard.clone()));
        r.register(CommandTool::new(system_broker_c.clone()));
        if let Some(graph) = graph_c {
            r.register(KnowledgeGraphTool::new(graph));
        }
        r.register(SpawnAgentTool::new(
            agent_manager_c2.clone(),
            weak_registry.clone(),
            skills.clone(),
            project_team.clone(),
        ));
        r.register(AgentDeleteTool::new(
            agent_manager_c2.clone(),
            safety.clone(),
            project_team.clone(),
        ));
        r.register(
            AgentTeamTool::new(
                agent_manager_c2.clone(),
                weak_registry.clone(),
                skills.clone(),
                safety.clone(),
                project_team.clone(),
            )
            .with_provider(provider.clone()),
        );
        r
    });

    // Build WebFetchTool, attaching the provider.
    let web_fetch = WebFetchTool::new().with_provider(provider.clone());
    registry.register(web_fetch);
    registry.register(ConversationHistoryTool::new(pool.clone()));
    let session_hook: Arc<dyn crate::session_hook::ToolSessionHook> =
        Arc::new(crate::session_hook::RuntimeSessionHook::new(pool.clone()));
    registry.register(SessionManageTool::new(conversation.clone()).with_hook(session_hook.clone()));
    registry.register(crate::tools::project::ProjectTool(project_requests.clone()));
    registry.register(cron_list_tool(cron_manager.clone()));

    // Inter-agent messaging tool.
    registry.register(AgentInboxTool::new(
        message_store.clone(),
        agent_manager.clone(),
    ));

    // Build SessionToolContext with Arc::new_cyclic so that tools which need a
    // Weak<SessionToolContext> back-reference (SessionSendTool,
    // DelegateToAgentTool, cron_manage_tool) can be registered/constructed inside the
    // closure without a retain cycle:
    //   SessionToolContext.pool → Arc<Tool> → Weak<SessionToolContext>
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
            epochs: epochs.clone(),
            spans: spans.clone(),
        };
        turn_out = Some(turn_ctx.clone());
        registry.register(SessionSendTool::new(turn_ctx.clone()).with_hook(session_hook.clone()));
        // DelegateToAgentTool needs both Weak<ToolRegistry> and Weak<SessionToolContext>.
        // Registered here (inside session_ctx's Arc::new_cyclic) so that `weak` is the
        // live back-reference rather than the permanently-dead Weak::new() sentinel that
        // was previously used when the tool was registered in the registry closure.
        registry.register(DelegateToAgentTool {
            project_team: project_team.clone(),
            agent_manager: agent_manager.clone(),
            provider: provider.clone(),
            config: config.clone(),
            registry: Arc::downgrade(&registry),
            session_ctx: weak.clone(),
            skill_manager: skills.clone(),
            task_memory: task_memory.clone(),
            conversation: conversation.clone(),
            home_dir: home_dir.clone(),
            safety: safety.clone(),
            epochs: epochs.clone(),
            session_hook: Some(session_hook.clone()),
        });
        registry.register(cron_manage_tool(
            cron_manager.clone(),
            safety.clone(),
            turn_ctx,
            system_broker.clone(),
        ));
        registry.set_disabled(capabilities.disabled_tools);
        SessionToolContext::with_external(registry.enabled_tools(), registry.clone())
            .with_basic_team(config.tool_scope == rushdino_common::config::ToolScope::Basic)
            .with_jev(jev.clone())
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
        cron_manager,
        workflow_broker: system_broker,
        task_memory,
        session_ctx,
        home_dir,
        broadcast_tx,
        message_notify,
        epochs,
        tracer,
        spans,
        turn_ctx: turn_out.expect("session context built"),
        project_team,
        project_requests,
        studio_actions,
    })
}
