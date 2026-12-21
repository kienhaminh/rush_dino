use std::sync::{Arc, RwLock};

use tokio::sync::oneshot;

use rushdino_common::{config::AuthMethod, Result};
use rushdino_providers::{types::ChatResponse, types::ThinkingLevel, Provider};

use crate::{
    agent_manager::AgentManager,
    conversation::ConversationManager,
    jev::JevClient,
    runtime::AgentRuntime,
    tool_registry::{SessionToolContext, ToolRegistry},
    usage_metrics_store::UsageMetricsStore,
};

mod agent_tools;
mod agents;
mod channels;
pub use channels::ChannelTurnInput;
pub(crate) mod assistant_runs;
pub(crate) mod background;
pub mod background_model;
pub mod background_processes;
pub mod bootstrap;
pub mod conversations;
pub mod decisions;
pub mod deps;
pub mod eval_turn;
pub mod fresh_bootstrap;
pub mod live_stream;
pub mod model_choice;
pub(crate) mod present_message;
pub(crate) mod prompt_cache;
pub mod react_loop;
pub(crate) mod react_loop_guard;
pub(crate) mod run_pause;
pub(crate) mod run_recovery;
mod skills;
pub(crate) mod steering;
pub mod subagents;
pub mod system_prompt;
pub(crate) mod turn_pipeline;
pub(crate) mod turn_runner;

use deps::build_engine_deps;

/// Tool rounds a turn may take when `agent.max_iterations` is unset. A coding task reads, edits
/// and re-runs checks for many rounds; 25 cut ordinary repository work off midway.
pub const DEFAULT_MAX_ITERATIONS: usize = 100;

#[derive(Debug, Clone)]
pub struct AgentConfig {
    pub tool_evaluation: bool,
    pub max_iterations: usize,
    pub max_context_tokens: usize,
    pub tool_timeout_secs: u64,
    /// Optional model override. When set, overrides the chat model choice for this agent's requests.
    pub model_override: Option<String>,
    pub thinking_level: ThinkingLevel,
    /// Delay in milliseconds between react loop iterations (after tool execution,
    /// before the next LLM call). Prevents rapid-fire tool cycling.
    pub turn_delay_ms: u64,
    /// Identical tool calls in a row that stop the turn as a loop stall.
    pub repeated_tool_calls: usize,
    pub compaction: rushdino_common::config::CompactionConfig,
    /// Characters of pinned-instruction text one context receives.
    pub pinned_instructions_max_chars: usize,
    /// Write a one-line reply when a chat turn starts tool work silently.
    pub acknowledge_tool_work: bool,
    /// Server-owned recovery: wake Main in one bounded recovery turn when a run hits a
    /// recoverable failure, and escalate teammate failures to Main.
    pub auto_recovery: bool,
    /// Optional live catalog resolver for gateway model context windows.
    pub context_window_lookup: Option<rushdino_providers::catalog::ContextWindowLookup>,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            tool_evaluation: false,
            max_iterations: DEFAULT_MAX_ITERATIONS,
            max_context_tokens: rushdino_providers::catalog::DEFAULT_CONTEXT_CAP,
            tool_timeout_secs: 30,
            model_override: None,
            thinking_level: ThinkingLevel::Medium,
            turn_delay_ms: 0,
            repeated_tool_calls: 3,
            compaction: Default::default(),
            pinned_instructions_max_chars: crate::pinned_instructions::DEFAULT_BUDGET_CHARS,
            acknowledge_tool_work: true,
            auto_recovery: true,
            context_window_lookup: None,
        }
    }
}

/// Result of a completed HTTP assistant run.
pub struct AssistantRunOutput {
    pub response: ChatResponse,
}

/// Dependencies extracted from `AgentEngine` to construct `rushdino_dreaming::Dreamer`.
pub struct DreamerParts {
    pub pool: Arc<sqlx::SqlitePool>,
    pub jev: Option<Arc<JevClient>>,
    pub decisions: Option<Arc<decisions::DecisionsClient>>,
    pub tracer: Arc<crate::tracing::TraceStore>,
    pub background: crate::background_model::BackgroundModels,
    pub agent_manager: Arc<AgentManager>,
    pub base_prompt: Arc<String>,
    pub home_dir: std::path::PathBuf,
    pub pinned_instructions_max_chars: usize,
    pub safety: Arc<crate::safety::Safety>,
    pub tool_registry: Arc<ToolRegistry>,
    pub skill_manager: Arc<crate::skill_manager::SkillManager>,
}

pub struct AgentEngine {
    pub(crate) provider: Arc<Provider>,
    pub(crate) pool: Arc<sqlx::SqlitePool>,
    pub(crate) conversation: Arc<ConversationManager>,
    pub tool_registry: Arc<ToolRegistry>,
    pub(crate) home_dir: std::path::PathBuf,
    pub(crate) skill_manager: Arc<crate::skill_manager::SkillManager>,
    pub(crate) agent_manager: Arc<AgentManager>,
    pub(crate) usage_metrics: Arc<UsageMetricsStore>,
    pub(crate) provider_name: String,
    pub(crate) jev: Option<Arc<JevClient>>,
    pub(crate) decisions: Option<Arc<decisions::DecisionsClient>>,
    pub(crate) session_ctx: Arc<SessionToolContext>,
    pub(crate) message_store: Arc<crate::agent_message_store::AgentMessageStore>,
    pub(crate) config: AgentConfig,
    /// Shared runtime override — same Arc as RuntimeState.thinking_level_override.
    pub(crate) thinking_level_override: Arc<RwLock<Option<ThinkingLevel>>>,
    pub(crate) runtime: Arc<AgentRuntime>,
    pub(crate) safety: Arc<crate::safety::Safety>,
    /// The runtime's held runs, shared with every engine built on it.
    pub(crate) pending_assistant_runs: Arc<assistant_runs::PendingAssistantRuns>,
    pub(crate) tracer: Arc<crate::tracing::TraceStore>,
    pub(crate) background: crate::background_model::BackgroundModels,
    pub(crate) images: Arc<crate::images::ImageGenerator>,
    pub(crate) process_launcher: Arc<background_processes::ProcessLauncher>,
    pub(crate) inbox_dispatcher: Arc<crate::inbox_dispatcher::InboxDispatcher>,
    inbox_task: std::sync::Mutex<Option<crate::inbox_dispatcher::InboxTask>>,
    live_stream: std::sync::RwLock<Option<Arc<live_stream::LiveStreamBus>>>,
    /// Asks the user a question for a run; a routine run asks through it at its step limit.
    operator: Option<crate::system_broker::SharedUserInputBroker>,
    pub(crate) attachment_hydrator: Option<Arc<dyn crate::media::hydrate::AttachmentHydrator>>,
}

pub(crate) struct AssistantRunJob {
    pub(crate) run_id: String,
    pub(crate) session_id: String,
    pub(crate) conversation_id: String,
    pub(crate) user_input: String,
    pub(crate) origin: assistant_runs::AdmissionOrigin,
    pub(crate) provider_override: Option<Arc<Provider>>,
    pub(crate) provider_name: String,
    pub(crate) model: String,
    pub(crate) thinking_level_override: Option<ThinkingLevel>,
    pub(crate) mission_id: Option<String>,
    pub(crate) ephemeral_context: Vec<rushdino_common::models::Message>,
    pub(crate) recovery_attempt: u8,
    pub(crate) completion_tx:
        Option<oneshot::Sender<std::result::Result<AssistantRunOutput, String>>>,
}

#[derive(Default)]
pub struct AssistantRunOverrides {
    /// Original operator text for a prompt enriched by a trusted server adapter.
    pub operator_source: Option<String>,
    pub mission_id: Option<String>,
    pub provider: Option<Arc<Provider>>,
    pub provider_name: Option<String>,
    pub model: Option<String>,
    pub profile_id: Option<String>,
    pub thinking_level: Option<ThinkingLevel>,
    pub selected_skills: Vec<crate::skill_manager::LoadedSkill>,
    /// Ephemeral User messages injected after the System cache breakpoint (e.g. playbook settings
    /// and `same_thread` check-in excerpts).
    pub ephemeral_context: Vec<rushdino_common::models::Message>,
    pub recovery_attempt: u8,
    /// Where content written outside the workspace reached what wakes this run (see
    /// `crate::source_reads::SourceReads::outside`).
    pub outside_sources: Vec<String>,
}

pub(crate) async fn persist_usage_metric_from_execution(
    usage_metrics: &UsageMetricsStore,
    conversation_id: &str,
    response: &ChatResponse,
    identity: &crate::tracing::ModelIdentity,
) {
    let Some(usage) = response.usage.as_ref() else {
        return;
    };

    if let Err(err) = usage_metrics
        .insert_usage(
            conversation_id,
            &identity.provider,
            &identity.model,
            &identity.auth_method,
            usage,
            response.ttft_ms,
            response.total_ms,
        )
        .await
    {
        tracing::warn!("failed to persist usage metric: {err}");
    }
}

impl AgentEngine {
    /// Loads persisted peer bots from SQLite into the engine's live roster.
    pub async fn hydrate_bots(&self) -> Result<()> {
        self.agent_manager.hydrate().await
    }

    pub fn start_background_work(self: &Arc<Self>) {
        self.inbox_dispatcher.set_engine(Arc::downgrade(self));
        let mut task = self
            .inbox_task
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if task.is_none() {
            *task = Some(self.inbox_dispatcher.clone().start());
        }
    }

    pub async fn stop_background_work(&self) {
        let task = self
            .inbox_task
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        if let Some(task) = task {
            let _ = task.stop.send(true);
            let _ = task.task.await;
        }
    }

    pub fn new(
        input: deps::EngineBuildInput,
        provider_name: String,
        auth_method: AuthMethod,
    ) -> Result<Self> {
        let provider = input.provider.clone();
        let jev = input.jev.clone();
        let decisions = input.decisions.clone();
        let config = input.config.clone();
        let thinking_level_override = input
            .thinking_level_override
            .clone()
            .unwrap_or_else(|| Arc::new(RwLock::new(None)));
        let runtime = input.runtime.clone();
        let safety = input.safety.clone();
        let background = crate::background_model::BackgroundModels::new(
            input.background.clone(),
            provider.clone(),
            provider_name.clone(),
        );
        let deps = build_engine_deps(
            input,
            crate::tracing::ModelIdentity {
                provider: provider_name.clone(),
                model: provider.model().to_owned(),
                auth_method: match auth_method {
                    AuthMethod::ApiKey => "apikey",
                    AuthMethod::OAuth => "oauth",
                    AuthMethod::Cli => "cli",
                }
                .to_owned(),
            },
        )?;

        let usage_metrics = Arc::new(
            UsageMetricsStore::new(deps.pool.clone())
                .with_commit_notifier(runtime.commit_notifier()),
        );

        let operator = deps.turn_ctx.operator.clone();
        let inbox_dispatcher = Arc::new(
            crate::inbox_dispatcher::InboxDispatcher::new(
                deps.turn_ctx.clone(),
                deps.message_store.clone(),
                deps.task_memory.clone(),
                deps.home_dir.clone(),
                deps.message_notify.clone(),
                safety.clone(),
            )
            .with_background(background.clone())
            .with_runtime(runtime.clone())
            .with_processes(deps.process_launcher.processes.clone()),
        );

        Ok(Self {
            inbox_dispatcher,
            inbox_task: Default::default(),
            live_stream: Default::default(),
            provider,
            pool: deps.pool.clone(),
            conversation: deps.conversation,
            tool_registry: deps.tool_registry,
            home_dir: deps.home_dir,
            skill_manager: deps.skill_manager,
            agent_manager: deps.agent_manager,
            usage_metrics,
            provider_name,
            jev,
            decisions,
            session_ctx: deps.session_ctx,
            message_store: deps.message_store,
            config,
            thinking_level_override,
            pending_assistant_runs: runtime.held_runs.clone(),
            runtime,
            safety,
            tracer: deps.tracer,
            background,
            images: deps.images,
            process_launcher: deps.process_launcher,
            operator,
            attachment_hydrator: deps.attachment_hydrator,
        })
    }

    /// The user's pinned instructions, within this engine's delivery budget.
    pub fn pinned_instructions(&self) -> crate::pinned_instructions::PinnedInstructions {
        crate::pinned_instructions::PinnedInstructions::new(
            self.pool.clone(),
            self.config.pinned_instructions_max_chars,
        )
    }

    /// Components needed to construct a `Dreamer` outside `rushdino-agent`.
    pub fn dreamer_parts(&self) -> DreamerParts {
        let base_prompt = crate::system_prompt::runtime_prompt(&self.agent_manager.get_main());
        DreamerParts {
            pool: self.pool.clone(),
            jev: self.jev.clone(),
            decisions: self.decisions.clone(),
            tracer: self.tracer.clone(),
            background: self.background.clone(),
            agent_manager: self.agent_manager.clone(),
            base_prompt: Arc::new(base_prompt),
            home_dir: self.home_dir.clone(),
            pinned_instructions_max_chars: self.config.pinned_instructions_max_chars,
            safety: self.safety.clone(),
            tool_registry: self.tool_registry.clone(),
            skill_manager: self.skill_manager.clone(),
        }
    }

    pub fn config(&self) -> &AgentConfig {
        &self.config
    }

    /// Effective thinking level: override if set, otherwise static config.
    pub fn effective_thinking_level(&self) -> ThinkingLevel {
        self.thinking_level_override
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .unwrap_or_else(|| self.config.thinking_level.clone())
    }

    pub fn skill_manager(&self) -> &crate::skill_manager::SkillManager {
        &self.skill_manager
    }

    pub fn agent_manager(&self) -> &AgentManager {
        &self.agent_manager
    }

    pub fn tool_registry(&self) -> &ToolRegistry {
        &self.tool_registry
    }

    pub fn session_ctx(&self) -> &SessionToolContext {
        &self.session_ctx
    }

    pub fn set_live_stream_bus(&self, bus: Arc<live_stream::LiveStreamBus>) {
        *self
            .live_stream
            .write()
            .unwrap_or_else(|error| error.into_inner()) = Some(bus);
    }

    pub fn live_stream_bus(&self) -> Option<Arc<live_stream::LiveStreamBus>> {
        self.live_stream
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    pub fn jev(&self) -> Option<Arc<JevClient>> {
        self.jev.clone()
    }

    pub fn provider(&self) -> Arc<Provider> {
        self.provider.clone()
    }
}

impl Drop for AgentEngine {
    fn drop(&mut self) {
        if let Some(task) = self
            .inbox_task
            .get_mut()
            .unwrap_or_else(|error| error.into_inner())
            .take()
        {
            task.task.abort();
        }
    }
}
