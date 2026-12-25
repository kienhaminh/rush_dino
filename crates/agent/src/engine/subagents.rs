//! Ephemeral and forked async subagents executed directly through the shared turn pipeline.
//!
//! Zero new SQLite tables: every subagent is a normal `runtime_runs` row with
//! `conversation_id = session_id = "subagent:<run_id>"`, `parent_session_id = <parent_conv_id>`,
//! `parent_run_id = <parent_run_id>`, and `source = "subagent:fresh" | "subagent:fork"`.
//!
//! Hard boundaries:
//! - Depth cap of 1 (`parent.delegation_depth > 0` is refused).
//! - Always runs as `TurnAuthority::Background` with `actor_is_main: false` and cleared operator/authority fields.
//! - Preserves parent outside-source taint (`source_reads`) and Space binding (`workspace_override` + `space_binding`).
//! - Runs strictly through `run_and_complete_turn` under `Safety::subagent_gate` and spend budget checks.

use std::{
    sync::{Arc, OnceLock, RwLock, Weak},
    time::{Duration, Instant},
};

use rushdino_common::{
    error::RefusalKind,
    models::{Message, Role},
    AppError, Result,
};
use rushdino_providers::{ModelTier, Provider};
use serde::Serialize;
use sqlx::{Row, SqlitePool};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::{
    agent_manager::AgentManager,
    background_processes::{BackgroundProcesses, DelegationProcessGuard},
    caller::TurnAuthority,
    conversation::ConversationManager,
    engine::{
        assistant_runs::history_ids,
        bootstrap::{title_from, Audience, TurnContext, TurnEnvelope},
        turn_pipeline::{
            assemble_turn_messages, prepare_prior_history, run_and_complete_turn,
            TurnExecutionInput,
        },
        AgentConfig,
    },
    media::hydrate::AttachmentHydrator,
    model_choice::resolve_delegation_model,
    pinned_instructions::PinnedInstructions,
    runtime::{AgentRuntime, AssistantRunParams, RunOriginMetadata},
    runtime_context::ToolExecutionContext,
    safety::Safety,
    source_reads::SourceReads,
    tool_registry::{SessionToolContext, ToolRegistry},
    tracing::{Attribution, Purpose, SpanKind, SpanOpener, SpanStart, TraceStore},
    usage_metrics_store::UsageMetricsStore,
};

pub const SUBAGENT_CONVERSATION_PREFIX: &str = "subagent:";
pub const SUBAGENT_SOURCE_FRESH: &str = "subagent:fresh";
pub const SUBAGENT_SOURCE_FORK: &str = "subagent:fork";

pub const DEFAULT_SUBAGENT_MAX_ITERATIONS: usize = 8;
pub const MIN_SUBAGENT_MAX_ITERATIONS: usize = 1;
pub const MAX_SUBAGENT_MAX_ITERATIONS: usize = 15;

pub const DEFAULT_SUBAGENT_TIMEOUT_SECS: u64 = 180;
pub const MIN_SUBAGENT_TIMEOUT_SECS: u64 = 10;
pub const MAX_SUBAGENT_TIMEOUT_SECS: u64 = 600;

pub const DEFAULT_WAIT_TIMEOUT_SECS: u64 = 120;
pub const MIN_WAIT_TIMEOUT_SECS: u64 = 1;
pub const MAX_WAIT_TIMEOUT_SECS: u64 = MAX_SUBAGENT_TIMEOUT_SECS;

const MAX_TASK_CHARS: usize = 16_000;

/// Strict read-only allowlist used when `read_only: true`.
pub const READ_ONLY_TOOLS: &[&str] = &[
    "read",
    "glob",
    "grep",
    "space",
    "web_search",
    "web_fetch",
    "context_map",
    "context_handoff_read",
    "skill_search",
    "skill_load",
    "app_guide",
];

/// Tools always withheld from subagents even when `read_only: false`.
pub const DENIED_SUBAGENT_TOOLS: &[&str] = &[
    "subagent",
    "send_user",
    "request_user_input",
    "render_ui",
    "preview_html",
    "follow_up",
    "group_chat",
    "manage_bots",
    "routines",
    "message_bot",
    "team_tasks",
    "runtime",
    "channel_send",
    "channel_react",
    "channel_profile",
    "channel_schedule",
    "channel_delivery",
    "channel_roles",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SubagentMode {
    #[default]
    Fresh,
    Fork,
}

impl SubagentMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fresh => "fresh",
            Self::Fork => "fork",
        }
    }

    pub fn source(self) -> &'static str {
        match self {
            Self::Fresh => SUBAGENT_SOURCE_FRESH,
            Self::Fork => SUBAGENT_SOURCE_FORK,
        }
    }

    pub fn from_source(source: &str) -> &'static str {
        match source {
            SUBAGENT_SOURCE_FORK => "fork",
            _ => "fresh",
        }
    }
}

#[derive(Debug, Clone)]
pub struct SubagentSpawnParams {
    pub task: String,
    pub mode: SubagentMode,
    pub read_only: bool,
    pub max_iterations: usize,
    pub timeout_secs: u64,
    pub model_tier: Option<ModelTier>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub struct SubagentRunStatus {
    pub run_id: String,
    pub state: String,
    pub mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub struct SubagentSpawnResult {
    pub run_id: String,
    pub conversation_id: String,
    pub mode: String,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Fails the `runtime_runs` row if the spawned subagent task panics or is dropped before
/// reaching a terminal state, preventing leaked `run_tokens` zombies.
struct SubagentRunGuard {
    runtime: Arc<AgentRuntime>,
    run_id: String,
    armed: bool,
}

impl SubagentRunGuard {
    fn new(runtime: Arc<AgentRuntime>, run_id: String) -> Self {
        Self {
            runtime,
            run_id,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for SubagentRunGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        self.armed = false;
        let runtime = self.runtime.clone();
        let run_id = std::mem::take(&mut self.run_id);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let _ = runtime
                    .mark_failed(&run_id, "Subagent task terminated unexpectedly.")
                    .await;
            });
        }
    }
}

pub struct SubagentRunner {
    pool: Arc<SqlitePool>,
    runtime: Arc<AgentRuntime>,
    safety: Arc<Safety>,
    conversation: Arc<ConversationManager>,
    provider: Arc<Provider>,
    agent_manager: Arc<AgentManager>,
    processes: Arc<BackgroundProcesses>,
    usage_metrics: Arc<UsageMetricsStore>,
    tracer: Arc<TraceStore>,
    spans: SpanOpener,
    config: AgentConfig,
    attachment_hydrator: Option<Arc<dyn AttachmentHydrator>>,
    registry: OnceLock<Weak<ToolRegistry>>,
    session_ctx: OnceLock<Weak<SessionToolContext>>,
}

impl SubagentRunner {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        pool: Arc<SqlitePool>,
        runtime: Arc<AgentRuntime>,
        safety: Arc<Safety>,
        conversation: Arc<ConversationManager>,
        provider: Arc<Provider>,
        agent_manager: Arc<AgentManager>,
        processes: Arc<BackgroundProcesses>,
        tracer: Arc<TraceStore>,
        spans: SpanOpener,
        config: AgentConfig,
        attachment_hydrator: Option<Arc<dyn AttachmentHydrator>>,
    ) -> Self {
        let usage_metrics = Arc::new(
            UsageMetricsStore::new(pool.clone()).with_commit_notifier(runtime.commit_notifier()),
        );
        Self {
            pool,
            runtime,
            safety,
            conversation,
            provider,
            agent_manager,
            processes,
            usage_metrics,
            tracer,
            spans,
            config,
            attachment_hydrator,
            registry: OnceLock::new(),
            session_ctx: OnceLock::new(),
        }
    }

    pub(crate) fn bind_tools(
        &self,
        registry: &Arc<ToolRegistry>,
        session_ctx: &Arc<SessionToolContext>,
    ) {
        let _ = self.registry.set(Arc::downgrade(registry));
        let _ = self.session_ctx.set(Arc::downgrade(session_ctx));
    }

    fn require_parent_conversation(parent_ctx: &ToolExecutionContext) -> Result<&str> {
        parent_ctx
            .conversation_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| {
                AppError::Validation("subagent requires an active conversation".to_owned())
            })
    }

    pub fn is_spawn_context_allowed(parent_ctx: &ToolExecutionContext) -> bool {
        parent_ctx.delegation_depth == 0
            && !parent_ctx.channel_group
            && parent_ctx.telegram_card_dm_id.is_none()
            && crate::channel_turn::channel_of_context(parent_ctx).is_none()
            && !crate::agent_loops::is_provisional_context(parent_ctx)
            && parent_ctx.turn != TurnAuthority::Background
    }

    pub fn validate_spawn_context(parent_ctx: &ToolExecutionContext) -> Result<()> {
        if parent_ctx.delegation_depth > 0 {
            return Err(AppError::Refused {
                kind: RefusalKind::Forbidden,
                code: "subagent_depth_exceeded",
                message: "subagents cannot spawn nested subagents (maximum depth is 1)".to_owned(),
            });
        }
        if parent_ctx.channel_group
            || parent_ctx.telegram_card_dm_id.is_some()
            || crate::channel_turn::channel_of_context(parent_ctx).is_some()
        {
            return Err(AppError::Refused {
                kind: RefusalKind::Forbidden,
                code: "subagent_channel_forbidden",
                message: "subagents are unavailable in outside channels".to_owned(),
            });
        }
        if crate::agent_loops::is_provisional_context(parent_ctx)
            || parent_ctx.turn == TurnAuthority::Background
        {
            return Err(AppError::Refused {
                kind: RefusalKind::Forbidden,
                code: "subagent_background_forbidden",
                message: "subagents cannot be spawned from background or provisional routine turns"
                    .to_owned(),
            });
        }
        let _ = Self::require_parent_conversation(parent_ctx)?;
        Ok(())
    }

    pub fn validate_spawn_params(params: &SubagentSpawnParams) -> Result<String> {
        let task = params.task.trim();
        if task.is_empty() || task.chars().count() > MAX_TASK_CHARS {
            return Err(AppError::Validation(format!(
                "task must contain 1 to {MAX_TASK_CHARS} characters"
            )));
        }
        if !(MIN_SUBAGENT_MAX_ITERATIONS..=MAX_SUBAGENT_MAX_ITERATIONS)
            .contains(&params.max_iterations)
        {
            return Err(AppError::Validation(format!(
                "max_iterations must be between {MIN_SUBAGENT_MAX_ITERATIONS} and {MAX_SUBAGENT_MAX_ITERATIONS}"
            )));
        }
        if !(MIN_SUBAGENT_TIMEOUT_SECS..=MAX_SUBAGENT_TIMEOUT_SECS).contains(&params.timeout_secs) {
            return Err(AppError::Validation(format!(
                "timeout_secs must be between {MIN_SUBAGENT_TIMEOUT_SECS} and {MAX_SUBAGENT_TIMEOUT_SECS}"
            )));
        }
        Ok(task.to_owned())
    }

    /// Builds a strictly isolated child [`ToolExecutionContext`] preserving containment
    /// (`source_reads` taint, `workspace_override`, `space_binding`) and stripping all
    /// operator/authority bindings.
    #[allow(clippy::too_many_arguments)]
    pub fn build_child_context(
        parent_ctx: &ToolExecutionContext,
        subagent_conv_id: &str,
        run_id: &str,
        mode: SubagentMode,
        read_only: bool,
        provider: Arc<Provider>,
        active_model: &str,
        cancel_token: CancellationToken,
        run_pool: Arc<SqlitePool>,
    ) -> ToolExecutionContext {
        let child_reads = SourceReads::default();
        for source in parent_ctx.source_reads.outside() {
            child_reads.record_outside(&source);
        }
        let parent_conv = parent_ctx.conversation_id.as_deref().unwrap_or("");
        ToolExecutionContext {
            background_process_allowed: !read_only && parent_ctx.background_process_allowed,
            desktop_turn: false,
            actor_id: parent_ctx.actor_id.clone(),
            actor_is_main: false,
            operator_messages: Arc::new(RwLock::new(Vec::new())),
            pin_receipt: Arc::new(RwLock::new(None)),
            source_reads: child_reads,
            tool_call_id: None,
            tool_image: None,
            action_request: None,
            desktop_cli_redactor: None,
            desktop_cli_closed: Arc::new(OnceLock::new()),
            generated_channel_images: None,
            channel_receipt_id: None,
            group_task_receipt: None,
            internal_peer_assignment: false,
            telegram_card_dm_id: None,
            channel_group: false,
            session_id: Some(subagent_conv_id.to_owned()),
            conversation_id: Some(subagent_conv_id.to_owned()),
            run_id: Some(run_id.to_owned()),
            delegation_depth: parent_ctx.delegation_depth.saturating_add(1),
            workspace_override: parent_ctx.workspace_override.clone(),
            space_binding: parent_ctx.space_binding.clone(),
            root_run_id: parent_ctx
                .root_run_id
                .clone()
                .or_else(|| parent_ctx.run_id.clone()),
            root_chat: None,
            operator_chat_id: None,
            parent_context: Some(format!("Subagent ({}) of {}", mode.as_str(), parent_conv)),
            turn: TurnAuthority::Background,
            mission_id: parent_ctx.mission_id.clone(),
            hop_count: parent_ctx.hop_count,
            turn_provider: Some(provider),
            turn_model: Some(active_model.to_owned()),
            run_pool: Some(run_pool),
            cancellation_token: Some(cancel_token),
            active_runtime: Arc::new(RwLock::new(parent_ctx.active_runtime())),
            pause_operator: None,
            loop_id: None,
            turn_prefix_snapshot: Arc::new(RwLock::new(None)),
            prompt_cache_key_override: (mode == SubagentMode::Fork).then(|| parent_conv.to_owned()),
            subagent_read_only: read_only,
            context_map_event_key: if mode == SubagentMode::Fork {
                parent_ctx.context_map_event_key.clone()
            } else {
                Some(subagent_conv_id.to_owned())
            },
        }
    }

    /// Selects the child's [`SessionToolContext`], enforcing `read_only` strictly when set
    /// and stripping disallowed subagent tools in all modes.
    pub fn build_child_session_ctx(
        base: &SessionToolContext,
        read_only: bool,
    ) -> SessionToolContext {
        if read_only {
            base.restricted_to(READ_ONLY_TOOLS)
                .inherit_tool_metrics(base)
        } else {
            base.excluding(DENIED_SUBAGENT_TOOLS)
        }
    }

    /// Assembles the child turn's messages without mutating the parent conversation.
    /// In `fork` mode, clones the parent's `turn_prefix_snapshot` (preserving `cache_breakpoint`
    /// markers) and appends only the focused task message; falls back to `prepare_prior_history`
    /// when no snapshot is present.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn prepare_messages(
        &self,
        parent_ctx: &ToolExecutionContext,
        parent_conv_id: &str,
        subagent_conv_id: &str,
        task: &str,
        mode: SubagentMode,
        active_model: &str,
        child_session_ctx: &SessionToolContext,
    ) -> Result<(Vec<Message>, Vec<String>)> {
        let request = Message::new(Uuid::new_v4().to_string(), Role::User, task.to_owned());
        if mode == SubagentMode::Fork {
            let snapshot = parent_ctx
                .turn_prefix_snapshot
                .read()
                .ok()
                .and_then(|g| g.clone());
            if let Some(prefix) = snapshot {
                let mut messages = (*prefix).clone();
                messages.push(request);
                let opening_ids = history_ids(&messages);
                return Ok((messages, opening_ids));
            }
            let mut history =
                prepare_prior_history(&self.conversation, parent_conv_id, active_model, &[])
                    .await?;
            let system = self
                .prepare_system_message(
                    parent_ctx,
                    subagent_conv_id,
                    child_session_ctx,
                    task,
                    &mut history,
                )
                .await?;
            return Ok(assemble_turn_messages(system, history, request));
        }

        let mut history = Vec::new();
        let system = self
            .prepare_system_message(
                parent_ctx,
                subagent_conv_id,
                child_session_ctx,
                task,
                &mut history,
            )
            .await?;
        Ok(assemble_turn_messages(system, history, request))
    }

    async fn prepare_system_message(
        &self,
        parent_ctx: &ToolExecutionContext,
        subagent_conv_id: &str,
        child_session_ctx: &SessionToolContext,
        task: &str,
        history: &mut Vec<Message>,
    ) -> Result<Message> {
        let actor_id = parent_ctx.actor_or_main();
        let bot = self
            .agent_manager
            .resolve(actor_id)
            .ok()
            .and_then(|id| self.agent_manager.get(&id))
            .unwrap_or_else(|| self.agent_manager.get_main());
        let audience = if !parent_ctx.source_reads.outside().is_empty() {
            Audience::Outside
        } else {
            Audience::Team
        };
        let turn_ctx = TurnContext {
            bot: &bot,
            tools: child_session_ctx,
            scope: TurnEnvelope {
                event: subagent_conv_id,
                policy_key: subagent_conv_id,
                chat: subagent_conv_id,
                mission: parent_ctx.mission_id.as_deref(),
                space: &parent_ctx.space_binding,
                receipt: None,
                trigger_text: Some(task),
                trigger_node_id: None,
                audience,
            },
            source: Some("subagent"),
            selected: &[],
        };
        let pins =
            PinnedInstructions::new(self.pool.clone(), self.config.pinned_instructions_max_chars);
        turn_ctx.prepare(&self.pool, pins, history).await
    }

    pub async fn spawn(
        self: &Arc<Self>,
        parent_ctx: &ToolExecutionContext,
        params: SubagentSpawnParams,
        wait: bool,
    ) -> Result<SubagentSpawnResult> {
        Self::validate_spawn_context(parent_ctx)?;
        let task = Self::validate_spawn_params(&params)?;
        let parent_conv_id = Self::require_parent_conversation(parent_ctx)?.to_owned();
        self.safety.check_spend_budget().await?;

        let registry = self
            .registry
            .get()
            .and_then(Weak::upgrade)
            .ok_or_else(|| AppError::Agent("subagent tool registry unavailable".to_owned()))?;
        let base_session_ctx = self
            .session_ctx
            .get()
            .and_then(Weak::upgrade)
            .ok_or_else(|| AppError::Agent("subagent session context unavailable".to_owned()))?;
        let child_session_ctx = if params.mode == SubagentMode::Fork {
            // Preserve the parent's exact tool definitions so provider prefix caching matches
            // byte-for-byte; `tool_orchestrator` enforces `DENIED_SUBAGENT_TOOLS` and
            // `subagent_read_only` (`READ_ONLY_TOOLS`) at dispatch time.
            Arc::clone(&base_session_ctx)
        } else {
            Arc::new(Self::build_child_session_ctx(
                &base_session_ctx,
                params.read_only,
            ))
        };

        let provider = parent_ctx
            .turn_provider
            .clone()
            .unwrap_or_else(|| self.provider.clone());
        let mut child_config = self.config.clone();
        child_config.max_iterations = params.max_iterations;
        child_config.acknowledge_tool_work = false;
        child_config.auto_recovery = false;
        let active_model = if let Some(tier) = params.model_tier {
            let resolved = resolve_delegation_model(&provider, tier);
            child_config.model_override = Some(resolved.model.clone());
            resolved.model
        } else if params.mode == SubagentMode::Fork {
            let model = parent_ctx
                .turn_model
                .clone()
                .unwrap_or_else(|| provider.model().to_owned());
            if model != provider.model() {
                child_config.model_override = Some(model.clone());
            }
            model
        } else {
            provider.model().to_owned()
        };

        let run_id = Uuid::new_v4().to_string();
        let subagent_conv_id = format!("{SUBAGENT_CONVERSATION_PREFIX}{run_id}");
        let short_title = format!("Subagent ({}): {}", params.mode.as_str(), title_from(&task));
        self.conversation
            .create_subagent_conversation(&subagent_conv_id, &short_title, &parent_conv_id)
            .await?;

        let metrics_identity =
            crate::background_model::trace_identity(&provider, provider.label(), &active_model);
        let trace = self
            .spans
            .with_identity(metrics_identity.clone())
            .root(SpanStart {
                attribution: Attribution {
                    conversation_id: Some(subagent_conv_id.clone()),
                    agent_id: Some(parent_ctx.actor_or_main().to_owned()),
                    ..Default::default()
                },
                ..SpanStart::new(
                    SpanKind::Request,
                    &format!("subagent:{}", params.mode.as_str()),
                )
            });

        self.runtime
            .insert_traced_assistant_run(
                &run_id,
                AssistantRunParams {
                    session_id: &subagent_conv_id,
                    conversation_id: &subagent_conv_id,
                    title: &short_title,
                    input_text: &task,
                    provider: provider.label(),
                    model: &active_model,
                    fallback_profile_id: None,
                    origin: RunOriginMetadata {
                        source: Some(params.mode.source().to_owned()),
                    },
                    parent_session_id: Some(&parent_conv_id),
                    parent_run_id: parent_ctx.run_id.as_deref(),
                    selected_skills: &[],
                },
                trace.trace_id.clone(),
            )
            .await?;

        let cancel_token = self.runtime.cancellation_token(&run_id).await;
        let child_ctx = Self::build_child_context(
            parent_ctx,
            &subagent_conv_id,
            &run_id,
            params.mode,
            params.read_only,
            provider.clone(),
            &active_model,
            cancel_token.clone(),
            self.pool.clone(),
        );
        let (messages, opening_ids) = match self
            .prepare_messages(
                parent_ctx,
                &parent_conv_id,
                &subagent_conv_id,
                &task,
                params.mode,
                &active_model,
                &child_session_ctx,
            )
            .await
        {
            Ok(built) => built,
            Err(err) => {
                trace.finish_error(Some(&err.to_string()));
                let _ = self.runtime.mark_failed(&run_id, &err.to_string()).await;
                return Err(err);
            }
        };

        let runner = Arc::clone(self);
        let spawned_run_id = run_id.clone();
        let spawned_conv_id = subagent_conv_id.clone();
        let timeout_secs = params.timeout_secs;
        let mode = params.mode;
        tokio::spawn(async move {
            let mut process_guard =
                DelegationProcessGuard::new(Some(runner.processes.clone()), spawned_run_id.clone());
            let mut run_guard =
                SubagentRunGuard::new(runner.runtime.clone(), spawned_run_id.clone());
            let abort_cancelled = |runtime: Arc<AgentRuntime>, run_id: String| async move {
                if let Ok(outcome) = runtime.abort_run(&run_id).await {
                    if !outcome.snapshot.state.is_terminal() {
                        let _ = runtime.mark_failed(&run_id, "Subagent cancelled.").await;
                    }
                }
            };
            let permit = tokio::select! {
                () = cancel_token.cancelled() => {
                    trace.finish_error(Some("Subagent cancelled before starting."));
                    abort_cancelled(runner.runtime.clone(), spawned_run_id.clone()).await;
                    run_guard.disarm();
                    process_guard.finish().await;
                    return;
                }
                permit = runner.safety.subagent_gate.acquire() => permit,
            };
            if cancel_token.is_cancelled() {
                drop(permit);
                trace.finish_error(Some("Subagent cancelled before starting."));
                abort_cancelled(runner.runtime.clone(), spawned_run_id.clone()).await;
                run_guard.disarm();
                process_guard.finish().await;
                return;
            }
            if let Err(err) = runner.safety.check_spend_budget().await {
                drop(permit);
                trace.finish_error(Some(&err.to_string()));
                let _ = runner
                    .runtime
                    .mark_failed(&spawned_run_id, &err.to_string())
                    .await;
                run_guard.disarm();
                process_guard.finish().await;
                return;
            }
            let _ = runner
                .runtime
                .mark_running(
                    &spawned_run_id,
                    &format!("Subagent ({}) entered active execution.", mode.as_str()),
                )
                .await;

            let turn = run_and_complete_turn(TurnExecutionInput {
                provider,
                tool_registry: registry,
                session_ctx: child_session_ctx,
                tool_context: &child_ctx,
                messages,
                config: &child_config,
                event_tx: None,
                forwarder: None,
                effective_run_id: &spawned_run_id,
                tracked_run_id: Some(&spawned_run_id),
                publish_run_output: false,
                conversation: &runner.conversation,
                conversation_id: &spawned_conv_id,
                opening_ids: &opening_ids,
                usage_metrics: &runner.usage_metrics,
                metrics_identity: &metrics_identity,
                tracer: Some(&runner.tracer),
                trace: &trace,
                trace_purpose: Some(Purpose::Delegation),
                user_msg_id_to_link: None,
                attachment_hydrator: runner.attachment_hydrator.as_ref(),
            });

            enum SubagentOutcome {
                Completed(String),
                Cancelled,
                TimedOut(String),
                Failed(String),
            }
            let outcome = tokio::select! {
                () = cancel_token.cancelled() => SubagentOutcome::Cancelled,
                timed = tokio::time::timeout(Duration::from_secs(timeout_secs), turn) => match timed {
                    Ok(Ok(response)) => SubagentOutcome::Completed(response.content),
                    Ok(Err(err)) => SubagentOutcome::Failed(err.to_string()),
                    Err(_) => SubagentOutcome::TimedOut(format!("Subagent timed out after {timeout_secs}s.")),
                }
            };
            drop(permit);
            match outcome {
                SubagentOutcome::Completed(output) => {
                    let _ = runner
                        .runtime
                        .mark_completed(&spawned_run_id, &output)
                        .await;
                }
                SubagentOutcome::Cancelled => {
                    trace.finish_error(Some("Subagent cancelled."));
                    abort_cancelled(runner.runtime.clone(), spawned_run_id.clone()).await;
                }
                SubagentOutcome::TimedOut(error) => {
                    cancel_token.cancel();
                    trace.finish_error(Some(&error));
                    let _ = runner.runtime.mark_failed(&spawned_run_id, &error).await;
                }
                SubagentOutcome::Failed(error) => {
                    // `run_and_complete_turn` already called `trace.finish_error`.
                    let _ = runner.runtime.mark_failed(&spawned_run_id, &error).await;
                }
            }
            run_guard.disarm();
            process_guard.finish().await;
        });

        if wait {
            let wait_secs = params
                .timeout_secs
                .clamp(MIN_WAIT_TIMEOUT_SECS, MAX_WAIT_TIMEOUT_SECS);
            let mut results = self
                .wait(
                    &parent_conv_id,
                    std::slice::from_ref(&run_id),
                    wait_secs,
                    parent_ctx.cancellation_token.as_ref(),
                )
                .await?;
            let finished = results
                .pop()
                .ok_or_else(|| AppError::NotFound(format!("subagent run not found: {run_id}")))?;
            return Ok(SubagentSpawnResult {
                run_id: finished.run_id,
                conversation_id: subagent_conv_id,
                mode: finished.mode,
                state: finished.state,
                output: finished.output,
                error: finished.error,
            });
        }

        Ok(SubagentSpawnResult {
            run_id,
            conversation_id: subagent_conv_id,
            mode: params.mode.as_str().to_owned(),
            state: "queued".to_owned(),
            output: None,
            error: None,
        })
    }

    async fn verify_owned_run(
        &self,
        parent_conv_id: &str,
        run_id: &str,
    ) -> Result<SubagentRunStatus> {
        let row = sqlx::query(
            "SELECT id, state, COALESCE(source, '') AS source, parent_session_id, title, output_text, error \
             FROM runtime_runs WHERE id = ?1",
        )
        .bind(run_id)
        .fetch_optional(self.pool.as_ref())
        .await?;
        let Some(row) = row else {
            return Err(AppError::NotFound(format!(
                "subagent run not found: {run_id}"
            )));
        };
        let source: String = row.get("source");
        let owner: Option<String> = row.get("parent_session_id");
        if !source.starts_with(SUBAGENT_CONVERSATION_PREFIX)
            || owner.as_deref() != Some(parent_conv_id)
        {
            return Err(AppError::Refused {
                kind: RefusalKind::Forbidden,
                code: "subagent_not_owned",
                message: format!("subagent run `{run_id}` is not owned by this conversation"),
            });
        }
        Ok(SubagentRunStatus {
            run_id: row.get("id"),
            state: row.get("state"),
            mode: SubagentMode::from_source(&source).to_owned(),
            title: row.get("title"),
            output: row.get("output_text"),
            error: row.get("error"),
        })
    }

    pub async fn status(
        &self,
        parent_ctx: &ToolExecutionContext,
        run_id: Option<&str>,
    ) -> Result<Vec<SubagentRunStatus>> {
        let parent_conv_id = Self::require_parent_conversation(parent_ctx)?;
        if let Some(id) = run_id.map(str::trim).filter(|s| !s.is_empty()) {
            return Ok(vec![self.verify_owned_run(parent_conv_id, id).await?]);
        }
        let rows = sqlx::query(
            "SELECT id, state, COALESCE(source, '') AS source, title, output_text, error \
             FROM runtime_runs \
             WHERE parent_session_id = ?1 AND source LIKE 'subagent:%' \
             ORDER BY created_at DESC LIMIT 20",
        )
        .bind(parent_conv_id)
        .fetch_all(self.pool.as_ref())
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| {
                let source: String = row.get("source");
                SubagentRunStatus {
                    run_id: row.get("id"),
                    state: row.get("state"),
                    mode: SubagentMode::from_source(&source).to_owned(),
                    title: row.get("title"),
                    output: row.get("output_text"),
                    error: row.get("error"),
                }
            })
            .collect())
    }

    pub async fn wait_for_runs(
        &self,
        parent_ctx: &ToolExecutionContext,
        run_ids: &[String],
        timeout_secs: u64,
    ) -> Result<Vec<SubagentRunStatus>> {
        let parent_conv_id = Self::require_parent_conversation(parent_ctx)?;
        let timeout_secs = timeout_secs.clamp(MIN_WAIT_TIMEOUT_SECS, MAX_WAIT_TIMEOUT_SECS);
        self.wait(
            parent_conv_id,
            run_ids,
            timeout_secs,
            parent_ctx.cancellation_token.as_ref(),
        )
        .await
    }

    async fn wait(
        &self,
        parent_conv_id: &str,
        run_ids: &[String],
        timeout_secs: u64,
        cancel_token: Option<&CancellationToken>,
    ) -> Result<Vec<SubagentRunStatus>> {
        if run_ids.is_empty() {
            return Err(AppError::Validation("run_ids must not be empty".to_owned()));
        }
        // Verify ownership for every requested run before waiting on any.
        let mut initial = Vec::with_capacity(run_ids.len());
        for raw_id in run_ids {
            let id = raw_id.trim();
            if id.is_empty() {
                return Err(AppError::Validation(
                    "run_ids must not contain empty values".to_owned(),
                ));
            }
            initial.push(self.verify_owned_run(parent_conv_id, id).await?);
        }
        let deadline = Instant::now() + Duration::from_secs(timeout_secs);
        let mut results = Vec::with_capacity(initial.len());
        for item in initial {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let snap = match cancel_token {
                Some(token) if token.is_cancelled() => {
                    return Err(AppError::Agent(
                        "Subagent wait cancelled because the parent run was aborted.".to_owned(),
                    ));
                }
                Some(token) => tokio::select! {
                    () = token.cancelled() => {
                        return Err(AppError::Agent(
                            "Subagent wait cancelled because the parent run was aborted.".to_owned(),
                        ));
                    }
                    res = self.runtime.wait_for_run(&item.run_id, remaining, true) => res?,
                },
                None => {
                    self.runtime
                        .wait_for_run(&item.run_id, remaining, true)
                        .await?
                }
            };
            results.push(SubagentRunStatus {
                run_id: snap.id,
                state: snap.state.as_str().to_owned(),
                mode: item.mode,
                title: Some(snap.title),
                output: snap.output_text,
                error: snap.error,
            });
        }
        Ok(results)
    }

    pub async fn cancel(
        &self,
        parent_ctx: &ToolExecutionContext,
        run_id: &str,
    ) -> Result<SubagentRunStatus> {
        let parent_conv_id = Self::require_parent_conversation(parent_ctx)?;
        let id = run_id.trim();
        if id.is_empty() {
            return Err(AppError::Validation("run_id is required".to_owned()));
        }
        let owned = self.verify_owned_run(parent_conv_id, id).await?;
        let outcome = self.runtime.abort_run(id).await?;
        Ok(SubagentRunStatus {
            run_id: outcome.snapshot.id,
            state: outcome.snapshot.state.as_str().to_owned(),
            mode: owned.mode,
            title: Some(outcome.snapshot.title),
            output: outcome.snapshot.output_text,
            error: outcome.snapshot.error,
        })
    }
}

#[cfg(test)]
#[path = "subagents_tests.rs"]
mod tests;
