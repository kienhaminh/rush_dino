use std::sync::{Arc, RwLock};

use tokio::sync::oneshot;

use rushdino_common::{config::AuthMethod, jev::JevClient, models::Message, models::Role, Result};
use rushdino_providers::{types::ChatResponse, types::ThinkingLevel, Provider};
use uuid::Uuid;

use crate::{
    agent_manager::AgentManager,
    conversation::ConversationManager,
    engine_deps::build_engine_deps,
    memory::MemoryManager,
    runtime::AgentRuntime,
    tool_registry::{SessionToolContext, ToolRegistry},
    usage_metrics_store::UsageMetricsStore,
};

#[derive(Debug, Clone)]
pub struct AgentConfig {
    pub tool_evaluation: bool,
    pub max_iterations: usize,
    pub max_context_tokens: usize,
    pub tool_timeout_secs: u64,
    pub system_prompt: String,
    /// Optional model override. When set, overrides the chat model choice for this agent's requests.
    pub model_override: Option<String>,
    pub thinking_level: ThinkingLevel,
    /// Max characters per bootstrap file injected into the system prompt.
    pub bootstrap_max_chars: usize,
    /// Max total characters for all bootstrap files combined.
    pub bootstrap_total_max_chars: usize,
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
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            tool_evaluation: false,
            max_iterations: 10,
            max_context_tokens: rushdino_providers::catalog::DEFAULT_CONTEXT_CAP,
            tool_timeout_secs: 30,
            model_override: None,
            system_prompt: "You are RushDino, a local-first AI agent.".to_owned(),
            thinking_level: ThinkingLevel::Medium,
            bootstrap_max_chars: crate::memory_bootstrap::DEFAULT_BOOTSTRAP_MAX_CHARS,
            bootstrap_total_max_chars: crate::memory_bootstrap::DEFAULT_BOOTSTRAP_TOTAL_MAX_CHARS,
            turn_delay_ms: 0,
            repeated_tool_calls: 3,
            compaction: Default::default(),
            pinned_instructions_max_chars: crate::pinned_instructions::DEFAULT_BUDGET_CHARS,
            acknowledge_tool_work: true,
        }
    }
}

/// Result of a completed HTTP assistant run.
pub struct AssistantRunOutput {
    pub response: ChatResponse,
}

pub struct AgentEngine {
    pub(crate) provider: Arc<Provider>,
    pub(crate) pool: Arc<sqlx::SqlitePool>,
    pub(crate) conversation: Arc<ConversationManager>,
    pub tool_registry: Arc<ToolRegistry>,
    pub(crate) memory: Arc<MemoryManager>,
    pub(crate) skill_manager: Arc<crate::skill_manager::SkillManager>,
    pub(crate) agent_manager: Arc<AgentManager>,
    pub(crate) usage_metrics: Arc<UsageMetricsStore>,
    pub(crate) provider_name: String,
    pub(crate) jev: Option<Arc<JevClient>>,
    pub(crate) routing_jev: Option<Arc<JevClient>>,
    pub(crate) session_ctx: Arc<SessionToolContext>,
    pub(crate) message_store: Arc<crate::agent_message_store::AgentMessageStore>,
    pub(crate) config: AgentConfig,
    /// Shared runtime override — same Arc as RuntimeState.thinking_level_override.
    pub(crate) thinking_level_override: Arc<RwLock<Option<ThinkingLevel>>>,
    pub(crate) runtime: Arc<AgentRuntime>,
    pub(crate) safety: Arc<crate::safety::Safety>,
    pub(crate) pending_assistant_runs: crate::engine_assistant_runs::PendingAssistantRuns,
    pub(crate) tracer: Arc<crate::tracing::TraceStore>,
    pub(crate) epochs: Arc<crate::epoch::EpochStore>,
    pub(crate) background: crate::background_model::BackgroundModels,
    pub(crate) images: Arc<crate::images::ImageGenerator>,
    pub(crate) process_launcher: Arc<crate::engine_background_processes::ProcessLauncher>,
    pub(crate) inbox_dispatcher: Arc<crate::inbox_dispatcher::InboxDispatcher>,
    inbox_task: std::sync::Mutex<Option<crate::inbox_dispatcher::InboxTask>>,
    pub(crate) pending_epoch_cache: Arc<crate::pending_epoch_cache::PendingEpochCache>,
}

pub(crate) struct AssistantRunJob {
    pub(crate) run_id: String,
    pub(crate) session_id: String,
    pub(crate) conversation_id: String,
    pub(crate) user_input: String,
    pub(crate) provider_override: Option<Arc<Provider>>,
    pub(crate) provider_name: String,
    pub(crate) model: String,
    pub(crate) thinking_level_override: Option<ThinkingLevel>,
    pub(crate) model_selection: Option<crate::model_routing::Selection>,
    pub(crate) permission_policy: crate::caller::PermissionPolicy,
    pub(crate) permission_task: Option<String>,
    pub(crate) permission_verified: bool,
    pub(crate) mission_id: Option<String>,
    pub(crate) oversight: Option<crate::agent_manager::OversightLevel>,
    pub(crate) completion_tx:
        Option<oneshot::Sender<std::result::Result<AssistantRunOutput, String>>>,
}

#[derive(Default)]
pub struct AssistantRunOverrides {
    pub permission_policy: crate::caller::PermissionPolicy,
    pub permission_task: Option<String>,
    pub oversight: Option<crate::agent_manager::OversightLevel>,
    pub provider: Option<Arc<Provider>>,
    pub provider_name: Option<String>,
    pub model: Option<String>,
    pub profile_id: Option<String>,
    pub thinking_level: Option<ThinkingLevel>,
    pub model_routing: Option<crate::model_routing::RoutingPolicy>,
    pub selected_skills: Vec<crate::skill_manager::LoadedSkill>,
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
        input: crate::engine_deps::EngineBuildInput,
        provider_name: String,
        auth_method: AuthMethod,
    ) -> Result<Self> {
        let provider = input.provider.clone();
        let jev = input.jev.clone();
        let routing_jev = input.review_jev.clone().map(|client| {
            Arc::new((*client).clone().with_usage_store(Arc::new(
                rushdino_common::service_usage::ServiceUsageStore::new(input.pool.clone()),
            )))
        });
        let config = input.config.clone();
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
                }
                .to_owned(),
            },
        )?;

        let usage_metrics = Arc::new(UsageMetricsStore::new(deps.pool.clone()));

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
            .with_runtime(runtime.clone()),
        );

        Ok(Self {
            inbox_dispatcher,
            inbox_task: Default::default(),
            provider,
            pool: deps.pool.clone(),
            conversation: deps.conversation,
            tool_registry: deps.tool_registry,
            memory: deps.memory,
            skill_manager: deps.skill_manager,
            agent_manager: deps.agent_manager,
            usage_metrics,
            provider_name,
            jev,
            routing_jev,
            session_ctx: deps.session_ctx,
            message_store: deps.message_store,
            config,
            thinking_level_override: Arc::new(RwLock::new(None)),
            runtime,
            safety,
            pending_assistant_runs: Default::default(),
            tracer: deps.tracer,
            epochs: deps.epochs,
            background,
            images: deps.images,
            process_launcher: deps.process_launcher,
            pending_epoch_cache: Arc::new(crate::pending_epoch_cache::PendingEpochCache::default()),
        })
    }

    pub fn invalidate_pending_epoch_cache(&self) {
        self.pending_epoch_cache.bump();
    }

    /// The recall hint for `user_input` (ADR 0051): a pointer at the tail of the context to the
    /// most related Memory item, if it clearly relates.
    pub(crate) async fn recall_hint_message(&self, user_input: &str) -> Option<Message> {
        let sources = crate::recall_hint::RecallSources {
            pool: self.pool.as_ref(),
            memory: self.memory.as_ref(),
        };
        let hint = crate::recall_hint::hint(&sources, user_input).await?;
        let mut message = Message::new(Uuid::new_v4().to_string(), Role::User, hint);
        message.is_ephemeral = Some(true);
        Some(message)
    }

    /// The user's pinned instructions, within this engine's delivery budget.
    pub fn pinned_instructions(&self) -> crate::pinned_instructions::PinnedInstructions {
        crate::pinned_instructions::PinnedInstructions::new(
            self.pool.clone(),
            self.config.pinned_instructions_max_chars,
        )
    }

    /// The body of the pinned instructions delivered.
    pub(crate) async fn pinned_section(&self) -> Option<String> {
        self.pinned_instructions().brief().await
    }

    /// The attribute a pin of `text` sets, chosen by Jev when it is available.
    pub async fn pin_attribute(&self, text: &str) -> String {
        self.pinned_instructions()
            .classify_attribute(self.jev.as_deref(), text)
            .await
    }

    pub fn config(&self) -> &crate::engine::AgentConfig {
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

    /// Replace the override Arc with an externally-managed shared one.
    /// Call immediately after construction to link the engine to RuntimeState.
    pub fn set_thinking_level_override_arc(&mut self, arc: Arc<RwLock<Option<ThinkingLevel>>>) {
        self.thinking_level_override = arc;
    }

    pub fn memory(&self) -> &MemoryManager {
        &self.memory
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
