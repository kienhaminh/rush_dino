use std::{
    path::PathBuf,
    sync::{Arc, RwLock, Weak},
};

use rushdino_common::{service_usage::ServiceUsageStore, Result};
use rushdino_providers::{types::ThinkingLevel, Provider};
use sqlx::SqlitePool;

use crate::{
    agent_manager::AgentManager,
    agent_message_store::AgentMessageStore,
    agent_task_memory::AgentTaskMemory,
    conversation::ConversationManager,
    engine::{turn_runner::AgentTurnCtx, AgentConfig},
    jev::JevClient,
    runtime::AgentRuntime,
    skill_manager::SkillManager,
    system_broker::SharedSystemBroker,
    tool_registry::{SessionToolContext, ToolContributor, ToolRegistry},
    tools::BuiltinToolContributor,
    tracing::{ModelIdentity, SpanOpener, TraceStore},
};

/// All inputs required to build a set of agent engine dependencies.
pub struct EngineBuildInput {
    pub provider: Arc<Provider>,
    pub pool: Arc<SqlitePool>,
    pub home_dir: PathBuf,
    pub tinyfish_api_key: Option<String>,
    pub tinyfish_search_endpoint: String,
    /// Hosts `web_search` may reach even when they resolve to private addresses.
    pub allowed_external_hosts: Vec<String>,
    pub gemini_api_key: Option<String>,
    pub config: AgentConfig,
    /// Shared runtime thinking-level override owned by the caller (e.g. `RuntimeState`).
    pub thinking_level_override: Option<Arc<RwLock<Option<ThinkingLevel>>>>,
    pub runtime: Arc<AgentRuntime>,
    pub system_broker: SharedSystemBroker,
    pub jev: Option<Arc<JevClient>>,
    pub decisions: Option<Arc<crate::engine::decisions::DecisionsClient>>,
    pub tracing_config: rushdino_common::config::TracingConfig,
    pub trace_secrets: Vec<String>,
    /// Optional live shared redactor owned by the server runtime so credential updates apply without rebuild.
    pub shared_redactor: Option<Arc<rushdino_security::SecretRedactor>>,
    pub safety: Arc<crate::safety::Safety>,
    pub capabilities: rushdino_common::config::CapabilitiesConfig,
    pub background: Option<Arc<dyn crate::background_model::BackgroundProviderSource>>,
    /// The server's background processes; they outlive the engine (ADR 0060).
    pub background_processes: Arc<crate::background_processes::BackgroundProcesses>,
    /// Additional tool contributors supplied by the server crate (e.g. `ServerCoreToolContributor`).
    pub tool_contributors: Vec<Arc<dyn ToolContributor>>,
    /// Optional hydrator that attaches images, native PDFs, video frames, and extracted text
    /// directly onto the current `Role::User` message before turn 1.
    pub attachment_hydrator: Option<Arc<dyn crate::media::hydrate::AttachmentHydrator>>,
    /// Optional durable sink that mirrors generated images (e.g. to S3 object storage).
    pub image_artifact_sink: Option<Arc<dyn crate::images::ImageArtifactSink>>,
}

pub struct EngineDeps {
    pub pool: Arc<SqlitePool>,
    pub conversation: Arc<ConversationManager>,
    pub tool_registry: Arc<ToolRegistry>,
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
    pub(crate) process_launcher: Arc<super::background_processes::ProcessLauncher>,
    pub attachment_hydrator: Option<Arc<dyn crate::media::hydrate::AttachmentHydrator>>,
}

pub fn build_engine_deps(
    input: EngineBuildInput,
    trace_identity: ModelIdentity,
) -> Result<EngineDeps> {
    let EngineBuildInput {
        provider,
        pool,
        home_dir,
        tinyfish_api_key,
        tinyfish_search_endpoint,
        allowed_external_hosts,
        gemini_api_key,
        config,
        thinking_level_override: _,
        runtime,
        system_broker,
        jev,
        decisions: _,
        tracing_config,
        trace_secrets,
        shared_redactor,
        safety,
        capabilities,
        background: _,
        background_processes,
        tool_contributors,
        attachment_hydrator,
        image_artifact_sink,
    } = input;
    let usage_store = Arc::new(ServiceUsageStore::new(pool.clone()));
    let jev = jev.map(|client| Arc::new((*client).clone().with_usage_store(usage_store.clone())));
    let redactor = shared_redactor
        .unwrap_or_else(|| Arc::new(rushdino_security::SecretRedactor::new(trace_secrets)));
    let tool_metrics = Arc::new(
        crate::tool_call_metrics::ToolCallMetricsStore::with_redactor(
            pool.clone(),
            jev.clone().filter(|_| config.tool_evaluation),
            redactor.clone(),
        ),
    );
    let tracer = TraceStore::with_redactor(
        pool.clone(),
        redactor,
        tracing_config.max_excerpt_bytes,
        tracing_config.channel_capacity,
    );
    let spans = SpanOpener::new(tracer.clone(), trace_identity);
    let skills = Arc::new(
        SkillManager::new(home_dir.join("skills")).with_disabled(capabilities.disabled_skills),
    );
    let task_memory = Arc::new(AgentTaskMemory::new(pool.clone()));
    let message_notify = runtime.inbox_notify();
    let message_store = Arc::new(AgentMessageStore::with_notify(
        pool.clone(),
        message_notify.clone(),
    ));

    let agent_manager = Arc::new(AgentManager::with_pool(
        pool.clone(),
        home_dir.join("agents"),
    ));

    let commit_notifier = runtime.commit_notifier();
    tracer.set_commit_notifier(commit_notifier.clone());
    let conversation = Arc::new(
        ConversationManager::new(pool.clone()).with_commit_notifier(commit_notifier.clone()),
    );

    let mut image_generator =
        crate::images::ImageGenerator::new(gemini_api_key, home_dir.join("documents/images"))
            .with_runtime_home(home_dir.clone())
            .with_image_broker(system_broker.clone())
            .with_usage_store(usage_store.clone());
    if let Some(sink) = image_artifact_sink {
        image_generator = image_generator.with_artifact_sink(sink);
    }
    let images = Arc::new(image_generator);
    let process_launcher = Arc::new(super::background_processes::ProcessLauncher {
        processes: background_processes,
        broker: system_broker.clone(),
        home: home_dir.clone(),
        safety: safety.clone(),
        tracer: Some(tracer.clone()),
    });

    let file_states = Arc::new(crate::file_state::FileStateStore::with_pool(
        crate::file_state::StalePolicy::default(),
        pool.clone(),
    ));
    let subagent_runner = Arc::new(super::subagents::SubagentRunner::new(
        pool.clone(),
        runtime.clone(),
        safety.clone(),
        conversation.clone(),
        provider.clone(),
        agent_manager.clone(),
        process_launcher.processes.clone(),
        tracer.clone(),
        spans.clone(),
        config.clone(),
        attachment_hydrator.clone(),
    ));
    let registry = Arc::new(ToolRegistry::new());
    registry.repo_context().set_runtime_home(home_dir.clone());
    registry.register_contributor(&BuiltinToolContributor {
        home_dir: home_dir.clone(),
        pool: pool.clone(),
        provider: provider.clone(),
        system_broker: system_broker.clone(),
        agent_manager: agent_manager.clone(),
        message_store: message_store.clone(),
        skills: skills.clone(),
        safety: Some(safety.clone()),
        file_states,
        images: images.clone(),
        process_launcher: process_launcher.clone(),
        usage_store,
        tinyfish_search_endpoint,
        tinyfish_api_key,
        allowed_external_hosts,
        tool_timeout_secs: config.tool_timeout_secs,
        pinned_instructions_max_chars: config.pinned_instructions_max_chars,
        commit_notifier,
        runtimes: registry.runtimes().clone(),
        activity: registry.activity().clone(),
        subagent_runner: Some(subagent_runner.clone()),
    });
    for contributor in tool_contributors {
        registry.register_contributor(contributor.as_ref());
    }

    let mut turn_out = None;
    let session_ctx = Arc::new_cyclic(|weak: &Weak<SessionToolContext>| {
        let turn_ctx = AgentTurnCtx {
            agent_manager: agent_manager.clone(),
            conversation: conversation.clone(),
            provider: provider.clone(),
            skills: skills.clone(),
            registry: Arc::downgrade(&registry),
            session_ctx: weak.clone(),
            config: config.clone(),
            spans: spans.clone(),
            operator: Some(system_broker.clone()),
            attachment_hydrator: attachment_hydrator.clone(),
        };
        turn_out = Some(turn_ctx);
        registry.set_disabled(capabilities.disabled_tools);
        SessionToolContext::with_external(registry.enabled_tools(), registry.clone())
            .with_tool_metrics(tool_metrics.clone())
    });
    subagent_runner.bind_tools(&registry, &session_ctx);
    Ok(EngineDeps {
        pool: pool.clone(),
        conversation,
        tool_registry: registry,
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
        attachment_hydrator,
    })
}
