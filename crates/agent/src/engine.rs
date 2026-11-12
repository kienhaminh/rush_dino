#[path = "engine_telegram_groups.rs"]
pub(crate) mod telegram_groups;

use std::sync::{Arc, RwLock};

use tokio::sync::{mpsc, oneshot};

use rushdino_common::{
    config::AuthMethod, jev::JevClient, models::Message, models::Role, Result, RichContent,
};
use rushdino_providers::{types::ChatChunk, types::ChatResponse, types::ThinkingLevel, Provider};
use serde_json::Value;
use uuid::Uuid;

use crate::{
    agent_manager::AgentManager,
    conversation::ConversationManager,
    cron_manager::CronManager,
    engine_deps::build_engine_deps,
    knowledge_graph::KnowledgeGraphAccess,
    memory::MemoryManager,
    runtime::AgentRuntime,
    system_broker::SharedSystemBroker,
    tool_registry::{SessionToolContext, ToolRegistry},
    usage_metrics_store::UsageMetricsStore,
};

#[derive(Debug, Clone)]
pub struct AgentConfig {
    pub tool_evaluation: bool,
    pub model_selection: rushdino_common::config::ModelSelection,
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
            model_selection: Default::default(),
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
    pub(crate) cron_manager: Arc<CronManager>,
    pub(crate) workflow_broker: SharedSystemBroker,
    pub(crate) usage_metrics: Arc<UsageMetricsStore>,
    pub(crate) provider_name: String,
    pub(crate) auth_method: AuthMethod,
    pub(crate) knowledge_graph: Option<Arc<dyn KnowledgeGraphAccess>>,
    pub(crate) jev: Option<Arc<JevClient>>,
    pub(crate) session_ctx: Arc<SessionToolContext>,
    pub(crate) message_store: Arc<crate::agent_message_store::AgentMessageStore>,
    pub project_team: Arc<crate::project_team::ProjectTeam>,
    pub project_requests: Arc<crate::project_requests::ProjectRequests>,
    /// Studio action calls waiting for the page that hosts their session.
    pub studio_actions: Arc<crate::studios::actions::StudioActionGate>,
    pub(crate) config: AgentConfig,
    /// Shared runtime override — same Arc as RuntimeState.thinking_level_override.
    pub(crate) thinking_level_override: Arc<RwLock<Option<ThinkingLevel>>>,
    pub(crate) runtime: Arc<AgentRuntime>,
    pub(crate) pending_assistant_runs: crate::engine_assistant_runs::PendingAssistantRuns,
    pub(crate) tracer: Arc<crate::tracing::TraceStore>,
    pub(crate) safety: Arc<crate::safety::Safety>,
    pub(crate) epochs: Arc<crate::epoch::EpochStore>,
    pub(crate) experiments: Arc<crate::experiments::ExperimentStore>,
    pub(crate) trials: Arc<crate::experiments::TrialStore>,
    pub(crate) suites: Arc<crate::experiments::SuiteStore>,
    pub(crate) trials_dir: std::path::PathBuf,
    pub(crate) background: crate::background_model::BackgroundModels,
    pub(crate) images: Arc<crate::images::ImageGenerator>,
    pub(crate) process_launcher: Arc<crate::engine_background_processes::ProcessLauncher>,
    inbox_dispatcher: Arc<crate::inbox_dispatcher::InboxDispatcher>,
    inbox_task: std::sync::Mutex<Option<crate::inbox_dispatcher::InboxTask>>,
    pub(crate) kg_ingestion_notify: Arc<tokio::sync::Notify>,
    kg_ingestion_task: std::sync::Mutex<Option<crate::inbox_dispatcher::InboxTask>>,
    pub(crate) pending_epoch_cache: Arc<crate::pending_epoch_cache::PendingEpochCache>,
}

#[derive(Debug, Clone)]
pub enum WsStreamEvent {
    ChatChunk {
        run_id: String,
        conversation_id: String,
        chunk: ChatChunk,
    },
    AssistantReset {
        run_id: String,
        conversation_id: String,
    },
    ToolStart {
        run_id: String,
        conversation_id: String,
        tool_call_id: String,
        tool_name: String,
        args: Value,
    },
    ToolEnd {
        run_id: String,
        conversation_id: String,
        tool_call_id: String,
        tool_name: String,
        result: String,
        is_error: bool,
    },
    AssistantMessage {
        run_id: String,
        conversation_id: String,
        /// The saved reply, so a client can address it (e.g. its panel state).
        message_id: Option<String>,
        content: String,
        rich_content: Option<RichContent>,
    },
    Error {
        run_id: String,
        conversation_id: String,
        message: String,
    },
    /// Wraps an inner event from a delegated agent, carrying metadata so the
    /// frontend can route it to the correct nested timeline.
    DelegateEvent {
        delegate_conversation_id: String,
        agent_name: String,
        delegation_depth: u8,
        inner: Box<WsStreamEvent>,
    },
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
    pub(crate) permission_policy: crate::caller::PermissionPolicy,
    pub(crate) permission_task: Option<String>,
    pub(crate) ws_event_tx: Option<mpsc::Sender<WsStreamEvent>>,
    pub(crate) completion_tx:
        Option<oneshot::Sender<std::result::Result<AssistantRunOutput, String>>>,
    pub(crate) task_id: Option<String>,
    /// The source the run was inserted with.
    pub(crate) source: Option<String>,
}

#[derive(Default)]
pub struct AssistantRunOverrides {
    pub permission_policy: crate::caller::PermissionPolicy,
    pub permission_task: Option<String>,
    pub model_selection: Option<rushdino_common::config::ModelSelection>,
    pub provider: Option<Arc<Provider>>,
    pub provider_name: Option<String>,
    pub model: Option<String>,
    pub profile_id: Option<String>,
    pub thinking_level: Option<ThinkingLevel>,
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
    pub fn start_background_work(self: &Arc<Self>) {
        let mut kg_task = self
            .kg_ingestion_task
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if kg_task.is_none() {
            if let Some(graph) = &self.knowledge_graph {
                *kg_task = Some(crate::engine_kg_ingestion::start(
                    self.pool.clone(),
                    graph.clone(),
                    self.kg_ingestion_notify.clone(),
                    self.tracer.clone(),
                    self.trace_identity(),
                ));
            }
        }
        drop(kg_task);
        let mut task = self
            .inbox_task
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if task.is_none() {
            *task = Some(self.inbox_dispatcher.clone().start(Arc::downgrade(self)));
        }
    }

    pub async fn stop_background_work(&self) {
        let kg_task = self
            .kg_ingestion_task
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        if let Some(task) = kg_task {
            let _ = task.stop.send(true);
            let _ = task.task.await;
        }
        let task = self
            .inbox_task
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        if let Some(task) = task {
            let _ = task.stop.send(true);
            let _ = task.task.await;
            match sqlx::query_scalar::<_,String>("SELECT p.run_id FROM runtime_run_projects p JOIN runtime_runs r ON r.id=p.run_id WHERE r.source IN ('project_pm','project_main') AND r.state NOT IN ('completed','failed','aborted')").fetch_all(self.pool.as_ref()).await {
                Ok(runs) => for run in runs {
                    if let Err(error) = self.workflow_broker.discard_run_decisions(&run).await { tracing::warn!(%error, "Project decisions cleanup failed"); }
                },
                Err(error) => tracing::warn!(%error, "Project run cleanup failed"),
            }
            let _ = self.project_requests.broadcast.send(serde_json::json!({"type":"conversation_activity","conversation_id":"desktop","source":"desktop","activity":"project_restart"}));
        }
    }

    pub fn new(
        input: crate::engine_deps::EngineBuildInput,
        provider_name: String,
        auth_method: AuthMethod,
    ) -> Result<Self> {
        let provider = input.provider.clone();
        let knowledge_graph = input.knowledge_graph.clone();
        let jev = input.jev.clone();
        let config = input.config.clone();
        let runtime = input.runtime.clone();
        let safety = input.safety.clone();
        let background = crate::background_model::BackgroundModels::new(
            input.background.clone(),
            provider.clone(),
            provider_name.clone(),
            jev.clone(),
            config.model_selection == rushdino_common::config::ModelSelection::Auto,
        );
        let deps = build_engine_deps(
            input,
            crate::tracing::ModelIdentity {
                provider: provider_name.clone(),
                model: provider.model().to_owned(),
                auth_method: match auth_method {
                    AuthMethod::ApiKey => "apikey",
                    AuthMethod::OAuth => "oauth",
                    AuthMethod::None => "none",
                }
                .to_owned(),
            },
        )?;

        let usage_metrics = Arc::new(UsageMetricsStore::new(deps.pool.clone()));
        let experiments = Arc::new(crate::experiments::ExperimentStore::new(deps.pool.clone()));
        let trials = Arc::new(crate::experiments::TrialStore::new(deps.pool.clone()));
        let suites = Arc::new(crate::experiments::SuiteStore::new(deps.pool.clone()));
        let trials_dir = crate::experiments::trials_dir(&deps.home_dir);

        let inbox_dispatcher = Arc::new(
            crate::inbox_dispatcher::InboxDispatcher::new(
                deps.turn_ctx.clone(),
                deps.message_store.clone(),
                deps.task_memory.clone(),
                deps.home_dir.clone(),
                deps.message_notify.clone(),
                safety.clone(),
            )
            .with_projects(deps.project_requests.clone())
            .with_background(background.clone()),
        );

        Ok(Self {
            inbox_dispatcher,
            inbox_task: Default::default(),
            kg_ingestion_task: Default::default(),
            kg_ingestion_notify: Arc::new(tokio::sync::Notify::new()),
            provider,
            pool: deps.pool.clone(),
            project_team: deps.project_team,
            project_requests: deps.project_requests,
            studio_actions: deps.studio_actions,
            conversation: deps.conversation,
            tool_registry: deps.tool_registry,
            memory: deps.memory,
            skill_manager: deps.skill_manager,
            agent_manager: deps.agent_manager,
            cron_manager: deps.cron_manager,
            workflow_broker: deps.workflow_broker,
            usage_metrics,
            provider_name,
            auth_method,
            knowledge_graph,
            jev,
            session_ctx: deps.session_ctx,
            message_store: deps.message_store,
            config,
            thinking_level_override: Arc::new(RwLock::new(None)),
            runtime,
            pending_assistant_runs: Default::default(),
            tracer: deps.tracer,
            safety,
            epochs: deps.epochs,
            experiments,
            trials,
            suites,
            trials_dir,
            background,
            images: deps.images,
            process_launcher: deps.process_launcher,
            pending_epoch_cache: Arc::new(crate::pending_epoch_cache::PendingEpochCache::default()),
        })
    }

    pub fn invalidate_pending_epoch_cache(&self) {
        self.pending_epoch_cache.bump();
    }

    pub(crate) async fn maybe_ingest_message(&self, source_type: &str, message: &Message) {
        if self.jev.is_some() && message.role != Role::User {
            return;
        }
        let Some(graph) = &self.knowledge_graph else {
            return;
        };
        if let Err(err) = graph
            .ingest_text(
                source_type,
                &message.id,
                &message.content,
                crate::project_scope::current().as_ref(),
            )
            .await
        {
            tracing::debug!("knowledge graph ingest failed for {}: {err}", message.id);
        }
    }

    /// The recall hint for `user_input` (ADR 0051): a pointer at the tail of the context to the
    /// most related Memory item and Library document of the turn's scope, if any clearly relates.
    pub(crate) async fn recall_hint_message(&self, user_input: &str) -> Option<Message> {
        let library =
            crate::library::Library::new((*self.pool).clone(), self.memory.root().clone(), None);
        let sources = crate::recall_hint::RecallSources {
            pool: self.pool.as_ref(),
            memory: self.memory.as_ref(),
            library: &library,
            graph: self.knowledge_graph.as_deref(),
        };
        let scope =
            crate::project_scope::current().unwrap_or(crate::project_scope::ProjectScope::Main);
        let hint = crate::recall_hint::hint(&sources, user_input, &scope).await?;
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

    /// The body of the pinned instructions delivered in `project`, or globally.
    pub(crate) async fn pinned_section(&self, project: Option<&str>) -> Option<String> {
        self.pinned_instructions().brief(project).await
    }

    /// The attribute a pin of `text` in `project` sets, chosen by Jev when it is available.
    pub async fn pin_attribute(&self, project: Option<&str>, text: &str) -> String {
        self.pinned_instructions()
            .classify_attribute(self.jev.as_deref(), project, text)
            .await
    }

    pub async fn route_model_effort_with_jev(
        &self,
        user_input: &str,
        provider: &Provider,
    ) -> Option<(String, ThinkingLevel)> {
        let (tier, effort) = self.background.route(user_input).await?;
        let resolved = provider.resolve_tier(tier);
        tracing::info!(
            model = %resolved.model,
            tier = %tier.as_str(),
            effort = ?effort,
            "Jev routed model and reasoning effort"
        );
        Some((resolved.model, effort))
    }

    /// Jev's model and effort for a Workflow node, never above `pinned`, the model the Workflow was
    /// made with; `None` in manual mode, where the node runs `pinned`.
    pub async fn route_workflow_node(
        &self,
        instructions: &str,
        provider: &Provider,
        pinned: &str,
    ) -> Option<(String, ThinkingLevel)> {
        if self.config.model_selection != rushdino_common::config::ModelSelection::Auto {
            return None;
        }
        let (tier, effort) = self.background.route(instructions).await?;
        let resolved = provider.resolve_tier(provider.cap_tier(tier, pinned));
        tracing::info!(model = %resolved.model, tier = %tier.as_str(), effort = ?effort, "Jev routed a Workflow node");
        Some((resolved.model, effort))
    }

    pub fn trace_store(&self) -> &Arc<crate::tracing::TraceStore> {
        &self.tracer
    }

    pub fn trace_identity(&self) -> crate::tracing::ModelIdentity {
        crate::tracing::ModelIdentity {
            provider: self.provider_name.clone(),
            model: self.provider.model().to_owned(),
            auth_method: match self.auth_method {
                rushdino_common::config::AuthMethod::ApiKey => "apikey",
                rushdino_common::config::AuthMethod::OAuth => "oauth",
                rushdino_common::config::AuthMethod::None => "none",
            }
            .to_owned(),
        }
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
            .kg_ingestion_task
            .get_mut()
            .unwrap_or_else(|error| error.into_inner())
            .take()
        {
            task.task.abort();
        }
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
