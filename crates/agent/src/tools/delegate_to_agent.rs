use std::{
    path::PathBuf,
    sync::{Arc, Weak},
    time::Duration,
};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use rushdino_common::{
    models::{Message, Role},
    AppError, Result,
};
use rushdino_providers::Provider;

use tokio::sync::mpsc;

use crate::{
    agent_manager::AgentManager,
    agent_task_memory::AgentTaskMemory,
    conversation::ConversationManager,
    conversation_completion::{TranscriptPolicy, TurnCompletion},
    engine::{AgentConfig, WsStreamEvent},
    engine_bootstrap::title_from,
    epoch::EpochStore,
    react_loop::{run_react_loop, StreamingEvent},
    session_hook::ChildRunStartParams,
    tool_registry::{SessionToolContext, Tool, ToolRegistry},
    tools::bash::{
        current_tool_execution_context, with_tool_execution_context, RootChat, ToolExecutionContext,
    },
};

/// Maximum nested delegation depth. Prevents infinite recursion when agents
/// delegate to each other in a cycle or when a chain grows too long.
pub const MAX_DELEGATION_DEPTH: u8 = 3;

/// Allows any agent to hand off a task to a named specialist agent.
///
/// Each delegation creates an isolated conversation in the database so the
/// sub-agent's message history is fully persisted and traceable. A [`Weak`]
/// reference to [`ToolRegistry`] is held to avoid a reference cycle:
/// `ToolRegistry → DelegateToAgentTool → ToolRegistry`.
/// Tools that are always available to every delegated agent, regardless of
/// the agent template's `tools` field.
pub const AGENT_BASE_TOOLS: &[&str] = &["delegate", "message"];

/// Parses the agent template's `tools` field (comma-separated) into a list of
/// tool names, merging in the always-available base tools.
///
/// Returns an empty vec when `tools` is `None`, which signals "unrestricted" —
/// the agent gets access to all tools in the parent pool.
pub(crate) fn parse_tool_list(tools: &Option<String>) -> Vec<String> {
    let Some(raw) = tools else {
        return Vec::new();
    };
    let mut names: Vec<String> = raw
        .split(',')
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect();
    for &base in AGENT_BASE_TOOLS {
        if !names.iter().any(|n| n == base) {
            names.push(base.to_owned());
        }
    }
    names
}

/// Delegations running at once across the process; more wait for a slot.
const MAX_PARALLEL_DELEGATIONS: usize = 4;
static DELEGATION_SLOTS: tokio::sync::Semaphore =
    tokio::sync::Semaphore::const_new(MAX_PARALLEL_DELEGATIONS);

const CONTINUATION_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct Continuation {
    #[serde(default)]
    version: u32,
    agent: String,
    task: String,
    conversation_id: String,
    child_run_id: String,
    opening_ids: Vec<String>,
    model_override: Option<String>,
    allowed_tools: Vec<String>,
    #[serde(default)]
    deny_all_tools: bool,
}

fn delegation_policy(
    template: &crate::agent_manager::AgentTemplate,
    saved: Option<&Continuation>,
    provider: &Provider,
    config: &AgentConfig,
    main: bool,
    requested_tier: Option<rushdino_providers::ModelTier>,
) -> (
    Option<Vec<String>>,
    Option<String>,
    crate::model_choice::AgentModel,
) {
    let choice = if main {
        crate::model_choice::resolve_delegation_model(
            provider,
            requested_tier.unwrap_or(rushdino_providers::ModelTier::Fast),
        )
    } else {
        crate::model_choice::resolve_agent_model(template, provider)
    };
    let model_override = if !main && choice.source == "default" {
        config
            .model_override
            .clone()
            .or_else(|| Some(choice.model.clone()))
    } else {
        Some(choice.model.clone())
    };
    // None is unrestricted; Some([]) explicitly grants no tools.
    let current = parse_tool_list(&template.tools);
    let mut allowed = (!current.is_empty()).then_some(current);
    let mut model_override = model_override;
    if let Some(saved) = saved {
        if saved.deny_all_tools {
            allowed = Some(Vec::new());
        } else if !saved.allowed_tools.is_empty() {
            allowed = Some(match allowed {
                None => saved.allowed_tools.clone(),
                Some(current) => current
                    .into_iter()
                    .filter(|name| saved.allowed_tools.contains(name))
                    .collect(),
            });
        }
        if saved.version == CONTINUATION_VERSION {
            model_override = saved.model_override.clone();
        }
    }
    (allowed, model_override, choice)
}

/// One lock per teammate session: delegations to different teammates run side by side, while
/// two to the same teammate take turns in its one transcript.
fn session_lock(session_id: &str) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: std::sync::LazyLock<
        std::sync::Mutex<
            std::collections::HashMap<String, std::sync::Weak<tokio::sync::Mutex<()>>>,
        >,
    > = std::sync::LazyLock::new(Default::default);
    let mut locks = LOCKS.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(lock) = locks.get(session_id).and_then(std::sync::Weak::upgrade) {
        return lock;
    }
    locks.retain(|_, lock| lock.strong_count() > 0);
    let lock = Arc::new(tokio::sync::Mutex::new(()));
    locks.insert(session_id.to_owned(), Arc::downgrade(&lock));
    lock
}

/// Serializes delegations that would write the same workspace, so each effect
/// belongs to one teammate (ADR 0093).
fn write_scope_lock(workspace: &str) -> Arc<tokio::sync::Mutex<()>> {
    session_lock(&format!("write-scope:{workspace}"))
}

#[cfg(any(test, feature = "test-support"))]
static SESSION_WAITS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, u64>>,
> = std::sync::LazyLock::new(Default::default);

/// Test seam: how many delegations have queued behind another on this teammate session.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn session_waits(session: &str) -> u64 {
    SESSION_WAITS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(session)
        .copied()
        .unwrap_or_default()
}

/// Teammate sessions wanted by nested delegations, keyed by the session their caller holds.
static SESSION_WANTS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, Vec<String>>>,
> = std::sync::LazyLock::new(Default::default);

/// A nested delegation's claim on a teammate session while it waits for or uses it.
struct SessionClaim {
    holder: String,
    wanted: String,
}

impl SessionClaim {
    /// `None` when the holder of `wanted` already waits, directly or through other teammates,
    /// on `holder`: waiting would never end.
    fn new(holder: &str, wanted: &str) -> Option<Self> {
        let mut wants = SESSION_WANTS
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut pending = vec![wanted];
        let mut seen = std::collections::HashSet::new();
        while let Some(session) = pending.pop() {
            if session == holder {
                return None;
            }
            if seen.insert(session) {
                pending.extend(wants.get(session).into_iter().flatten().map(String::as_str));
            }
        }
        wants
            .entry(holder.to_owned())
            .or_default()
            .push(wanted.to_owned());
        Some(Self {
            holder: holder.to_owned(),
            wanted: wanted.to_owned(),
        })
    }
}

impl Drop for SessionClaim {
    fn drop(&mut self) {
        let mut wants = SESSION_WANTS
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(sessions) = wants.get_mut(&self.holder) {
            if let Some(index) = sessions.iter().position(|session| *session == self.wanted) {
                sessions.swap_remove(index);
            }
            if sessions.is_empty() {
                wants.remove(&self.holder);
            }
        }
    }
}

const ABORT_POLL_INTERVAL: Duration = Duration::from_millis(25);
const DELEGATION_ABORTED_REASON: &str = "Delegation aborted.";

async fn abort_child_run_if_live(pool: &sqlx::SqlitePool, run_id: &str) -> Result<()> {
    let now = chrono::Utc::now().to_rfc3339();
    sqlx::query(
        r#"
        UPDATE runtime_runs
        SET state = 'aborted',
            abort_requested = 1,
            active_tool = NULL,
            reason = COALESCE(reason, ?2),
            error = COALESCE(error, ?2),
            started_at = COALESCE(started_at, ?3),
            completed_at = COALESCE(completed_at, ?3),
            updated_at = ?3
        WHERE id = ?1 AND state NOT IN ('completed', 'failed', 'aborted')
        "#,
    )
    .bind(run_id)
    .bind(DELEGATION_ABORTED_REASON)
    .bind(&now)
    .execute(pool)
    .await?;
    Ok(())
}

async fn wait_for_delegation_abort(
    pool: Arc<sqlx::SqlitePool>,
    child_run_id: String,
    parent_run_id: Option<String>,
) {
    loop {
        let aborted: bool = match parent_run_id.as_deref() {
            Some(parent_id) => sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM runtime_runs WHERE id IN (?1, ?2) AND (abort_requested != 0 OR state = 'aborted'))",
            )
            .bind(&child_run_id)
            .bind(parent_id)
            .fetch_one(pool.as_ref())
            .await
            .unwrap_or(false),
            None => sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM runtime_runs WHERE id = ?1 AND (abort_requested != 0 OR state = 'aborted'))",
            )
            .bind(&child_run_id)
            .fetch_one(pool.as_ref())
            .await
            .unwrap_or(false),
        };
        if aborted {
            return;
        }
        tokio::time::sleep(ABORT_POLL_INTERVAL).await;
    }
}

struct ChildRunLifecycleGuard {
    pool: Arc<sqlx::SqlitePool>,
    background_processes: Arc<crate::background_processes::BackgroundProcesses>,
    child_run_id: String,
    finalized: bool,
}

impl ChildRunLifecycleGuard {
    fn new(
        pool: Arc<sqlx::SqlitePool>,
        background_processes: Arc<crate::background_processes::BackgroundProcesses>,
        child_run_id: String,
    ) -> Self {
        Self {
            pool,
            background_processes,
            child_run_id,
            finalized: false,
        }
    }

    async fn disarm(&mut self) {
        self.finalized = true;
        self.background_processes
            .stop_run(
                &self.child_run_id,
                crate::background_processes::reason::DELEGATION_ENDED,
            )
            .await;
    }

    async fn abort_now(&mut self) {
        self.finalized = true;
        let stop = self.background_processes.stop_run(
            &self.child_run_id,
            crate::background_processes::reason::DELEGATION_ENDED,
        );
        let abort = abort_child_run_if_live(&self.pool, &self.child_run_id);
        let (_, abort_res) = tokio::join!(stop, abort);
        if let Err(error) = abort_res {
            tracing::warn!(
                run_id = %self.child_run_id,
                %error,
                "failed to finalize aborted delegated child run"
            );
        }
    }
}

impl Drop for ChildRunLifecycleGuard {
    fn drop(&mut self) {
        if self.finalized {
            return;
        }
        self.finalized = true;
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let pool = self.pool.clone();
        let background_processes = self.background_processes.clone();
        let child_run_id = self.child_run_id.clone();
        handle.spawn(async move {
            let stop = background_processes.stop_run(
                &child_run_id,
                crate::background_processes::reason::DELEGATION_ENDED,
            );
            let abort = abort_child_run_if_live(&pool, &child_run_id);
            let (_, abort_res) = tokio::join!(stop, abort);
            if let Err(error) = abort_res {
                tracing::warn!(
                    run_id = %child_run_id,
                    %error,
                    "failed to finalize dropped delegated child run"
                );
            }
        });
    }
}

pub struct DelegateToAgentTool {
    pub agent_manager: Arc<AgentManager>,
    pub provider: Arc<Provider>,
    pub config: AgentConfig,
    /// Weak reference prevents a retain-cycle with the registry that owns this tool.
    pub registry: Weak<ToolRegistry>,
    /// Weak reference prevents a retain-cycle with SessionToolContext that indirectly
    /// owns this tool via the tool pool.
    pub session_ctx: Weak<SessionToolContext>,
    pub skill_manager: Arc<crate::skill_manager::SkillManager>,
    pub task_memory: Arc<AgentTaskMemory>,
    pub conversation: Arc<ConversationManager>,
    /// Home directory (~/.rushdino) used to create per-agent workspace dirs.
    pub home_dir: PathBuf,
    pub safety: Arc<crate::safety::Safety>,
    pub epochs: Arc<EpochStore>,
    pub background_processes: Arc<crate::background_processes::BackgroundProcesses>,
    pub session_hook: Option<Arc<dyn crate::session_hook::ToolSessionHook>>,
}

#[async_trait]
impl Tool for DelegateToAgentTool {
    fn name(&self) -> &str {
        "delegate"
    }

    /// Several delegations in one step run side by side; see `session_lock`.
    fn concurrency_safe(&self) -> bool {
        true
    }

    fn description(&self) -> &str {
        "Delegate the current task to a specialist agent. \
         See the Available Agents list in your system prompt."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "agent_name": {
                    "type": "string",
                    "description": "Name of the target agent (e.g. 'researcher', 'code-reviewer')"
                },
                "task": {
                    "type": "string",
                    "description": "The task description to pass to the target agent"
                },
                "model_tier": {
                    "type": "string",
                    "enum": ["fast", "balanced", "deep"],
                    "description": "Main selects the capability needed for this task: fast for routine work (default), balanced for substantial work, deep for unusually difficult reasoning or complex work."
                }
            },
            "required": ["agent_name", "task"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let agent_name = args
            .get("agent_name")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("agent_name is required".to_owned()))?;
        let task = args
            .get("task")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("task is required".to_owned()))?;
        let continuation: Option<Continuation> = crate::approval_checkpoint::child_metadata()
            .map(serde_json::from_value)
            .transpose()
            .map_err(|error| {
                AppError::Agent(format!("invalid delegation continuation: {error}"))
            })?;
        if continuation
            .as_ref()
            .is_some_and(|saved| saved.agent != agent_name || saved.task != task)
        {
            return Err(AppError::Agent(
                "delegation continuation does not match the pending call".into(),
            ));
        }
        // Read the task-local context once; used both for the depth guard and
        // to propagate session IDs into the child context.
        let parent_ctx = current_tool_execution_context().unwrap_or(ToolExecutionContext {
            actor_id: String::new(),
            session_id: None,
            conversation_id: None,
            run_id: None,
            delegation_depth: 0,
            turn: crate::caller::Turn::Agent,
            permission_policy: crate::caller::PermissionPolicy::default(),
            permission_task: None,
            workspace_override: None,
            root_run_id: None,
            root_chat: None,
            parent_context: None,
            ws_event_tx: None,
        });
        let current_depth = parent_ctx.delegation_depth;
        let requested_tier = args
            .get("model_tier")
            .map(|value| {
                value
                    .as_str()
                    .and_then(rushdino_providers::ModelTier::parse)
                    .ok_or_else(|| {
                        AppError::Validation("model_tier must be fast, balanced or deep".into())
                    })
            })
            .transpose()?;
        if requested_tier.is_some() && parent_ctx.actor_id != "main" {
            return Err(AppError::Validation(
                "only Main can select a delegation model tier".into(),
            ));
        }

        // Enforce delegation depth limit to prevent infinite recursion.
        if current_depth >= MAX_DELEGATION_DEPTH {
            return Err(AppError::Agent(format!(
                "max delegation depth ({MAX_DELEGATION_DEPTH}) reached; cannot delegate to {agent_name}"
            )));
        }

        // Load the target agent's template (system prompt, description, etc.).
        let template = self.agent_manager.get(agent_name);
        if continuation
            .as_ref()
            .is_some_and(|saved| saved.version != CONTINUATION_VERSION)
            && template
                .as_ref()
                .is_none_or(|template| template.name != agent_name)
        {
            return Err(AppError::Agent(format!(
                "saved delegation for teammate {agent_name} predates tool/model policy recording and the teammate can no longer be resolved, so it was not resumed"
            )));
        }
        let template =
            template.ok_or_else(|| AppError::Agent(format!("unknown agent: {agent_name}")))?;
        if continuation
            .as_ref()
            .is_some_and(|saved| saved.version == 0 && saved.allowed_tools.is_empty())
        {
            return Err(AppError::Agent(format!(
                "saved delegation for teammate {agent_name} predates tool/model policy recording and has no recorded tool restrictions, so it was not resumed"
            )));
        }
        if self
            .safety
            .auto_pause
            .is_paused(crate::safety::ItemKind::Agent, agent_name)
            .await?
        {
            return Err(crate::safety::agent_paused(agent_name));
        }

        // Upgrade the Weak<ToolRegistry> — the registry must still be alive.
        let registry = self
            .registry
            .upgrade()
            .ok_or_else(|| AppError::Agent("tool registry unavailable".to_owned()))?;
        let session_ctx = self
            .session_ctx
            .upgrade()
            .ok_or_else(|| AppError::Agent("session context unavailable".to_owned()))?;

        let caller = parent_ctx.conversation_id.as_deref().ok_or_else(|| {
            AppError::Validation("delegation needs a calling conversation".to_owned())
        })?;
        let binding = self
            .epochs
            .conversation_binding(caller)
            .await?
            .ok_or_else(|| {
                AppError::Validation(format!("conversation {caller} has no bound epoch"))
            })?;
        let (epoch, variant) = (binding.epoch, binding.variant);
        let conv_id_str = continuation
            .as_ref()
            .map(|saved| saved.conversation_id.clone())
            .unwrap_or_else(|| agent_name.to_lowercase().replace(' ', "-"));
        // A nested caller holds its own session, so it may wait only where no wait comes back.
        let _claim = match parent_ctx.conversation_id.as_deref() {
            Some(holder) if current_depth > 0 => {
                Some(SessionClaim::new(holder, &conv_id_str).ok_or_else(|| {
                    AppError::Agent(format!(
                        "cannot delegate to {agent_name}: its session is held by a delegation waiting on this one"
                    ))
                })?)
            }
            _ => None,
        };
        let child_run_id = continuation
            .as_ref()
            .map(|saved| saved.child_run_id.clone())
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let provider =
            crate::model_choice::current_provider().unwrap_or_else(|| self.provider.clone());
        let (allowed, model_override, choice) = delegation_policy(
            &template,
            continuation.as_ref(),
            &provider,
            &self.config,
            parent_ctx.actor_id == "main",
            requested_tier,
        );
        let child_config = AgentConfig {
            model_override,
            ..self.config.clone()
        };
        if crate::approval_checkpoint::current().is_some() && continuation.is_none() {
            let reserved = serde_json::to_value(Continuation {
                version: CONTINUATION_VERSION,
                agent: agent_name.to_owned(),
                task: task.to_owned(),
                conversation_id: conv_id_str.clone(),
                child_run_id: child_run_id.clone(),
                opening_ids: Vec::new(),
                model_override: child_config.model_override.clone(),
                allowed_tools: allowed.clone().unwrap_or_default(),
                deny_all_tools: allowed.as_ref().is_some_and(Vec::is_empty),
            })
            .map_err(|error| {
                AppError::Agent(format!("invalid delegation continuation: {error}"))
            })?;
            crate::approval_checkpoint::ensure_child_metadata(reserved);
            crate::approval_checkpoint::flush().await?;
        }
        // Only top-level delegations take a slot: a nested one waiting on a slot its own
        // ancestor holds would never be served.
        let _slot = if current_depth == 0 {
            Some(
                DELEGATION_SLOTS
                    .acquire()
                    .await
                    .map_err(|_| AppError::Agent("delegation slots are closed".into()))?,
            )
        } else {
            None
        };
        let session = session_lock(&conv_id_str);
        #[cfg(any(test, feature = "test-support"))]
        if session.try_lock().is_err() {
            *SESSION_WAITS
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .entry(conv_id_str.clone())
                .or_default() += 1;
        }
        let _session = session.lock().await;
        if continuation.is_none() {
            self.conversation
                .create_agent_conversation_with_id(
                    &conv_id_str,
                    &format!("{agent_name}: {}", title_from(task)),
                )
                .await?;
        }
        let parent_session = parent_ctx
            .session_id
            .as_deref()
            .or(parent_ctx.conversation_id.as_deref());
        let parent_run = parent_ctx.run_id.as_deref();
        if let Some(hook) = self
            .session_hook
            .as_ref()
            .filter(|_| continuation.is_none())
        {
            let _ = hook.on_session_created(&conv_id_str, parent_session).await;
        }

        if crate::approval_checkpoint::current().is_some() {
            let reserved = serde_json::to_value(Continuation {
                version: CONTINUATION_VERSION,
                agent: agent_name.to_owned(),
                task: task.to_owned(),
                conversation_id: conv_id_str.clone(),
                child_run_id: child_run_id.clone(),
                opening_ids: continuation
                    .as_ref()
                    .map(|saved| saved.opening_ids.clone())
                    .unwrap_or_default(),
                model_override: child_config.model_override.clone(),
                allowed_tools: allowed.clone().unwrap_or_default(),
                deny_all_tools: allowed.as_ref().is_some_and(Vec::is_empty),
            })
            .map_err(|error| {
                AppError::Agent(format!("invalid delegation continuation: {error}"))
            })?;
            crate::approval_checkpoint::set_child_metadata(reserved, true);
            crate::approval_checkpoint::flush().await?;
        }
        if let Some(hook) = self
            .session_hook
            .as_ref()
            .filter(|_| continuation.is_none())
        {
            let child_title = format!("{agent_name}: {}", title_from(task));
            let _ = hook
                .on_child_run_started(ChildRunStartParams {
                    run_id: &child_run_id,
                    child_session_id: &conv_id_str,
                    title: &child_title,
                    input_text: task,
                    parent_session_id: parent_session,
                    parent_run_id: parent_run,
                    source: "tool:delegate",
                })
                .await;
        } else {
            let now = chrono::Utc::now().to_rfc3339();
            sqlx::query(
                "INSERT OR IGNORE INTO runtime_runs (id, kind, state, source, session_id, conversation_id, title, input_text, provider, model, policy_decision, approval_state, sandbox_state, effective_scope, abort_requested, parent_session_id, parent_run_id, created_at, started_at, updated_at) VALUES (?1, 'assistant', 'running', 'tool:delegate', ?2, ?2, ?3, ?4, 'internal', 'agent', 'allow', 'not_required', 'unknown', 'workspace', 0, ?5, ?6, ?7, ?7, ?7)",
            )
            .bind(&child_run_id)
            .bind(&conv_id_str)
            .bind(format!("{agent_name}: {}", title_from(task)))
            .bind(task)
            .bind(parent_session)
            .bind(parent_run)
            .bind(&now)
            .execute(self.conversation.pool().as_ref())
            .await?;
        }
        let mut child_run_guard = ChildRunLifecycleGuard::new(
            self.conversation.pool().clone(),
            self.background_processes.clone(),
            child_run_id.clone(),
        );
        let setup = async {
            // --- Per-agent tool scoping ---
            let refs: Vec<&str> = allowed
                .as_deref()
                .unwrap_or_default()
                .iter()
                .map(String::as_str)
                .collect();
            let scoped_ctx = Arc::new(if allowed.as_ref().is_some_and(Vec::is_empty) {
                session_ctx.restricted_to(&[])
            } else {
                session_ctx.for_teammate(&refs)
            });

            // --- Per-agent workspace isolation ---
            let agent_workspace = self
                .home_dir
                .join("agents")
                .join(agent_name)
                .join("workspace");
            std::fs::create_dir_all(&agent_workspace)
                .map_err(|e| AppError::Agent(format!("failed to create agent workspace: {e}")))?;

            let tool_names: Vec<String> = scoped_ctx
                .active_definitions()
                .iter()
                .map(|d| d.name.clone())
                .collect();
            let pins = crate::pinned_instructions::PinnedInstructions::new(
                self.conversation.pool().clone(),
                self.config.pinned_instructions_max_chars,
            )
            .brief()
            .await;
            let mut messages = crate::agent_run_prompt::agent_run_messages(
                epoch.require_agent_prompt(agent_name)?,
                &agent_workspace,
                &tool_names,
                &[
                    (
                        "Your Task History",
                        self.task_memory.load_task_log(&conv_id_str),
                    ),
                    ("Parent Context", parent_ctx.parent_context.clone()),
                    (crate::pinned_instructions::TITLE, pins),
                ],
            );

            let child_parent_context = Some(format!(
                "Delegated by parent agent. Task: {}",
                if task.len() > 500 { &task[..500] } else { task }
            ));

            // Keep global agent sessions stable.
            if continuation.is_none() {
                self.epochs
                    .bind_conversation(&conv_id_str, &epoch.id, variant)
                    .await?;
            }

            messages.push(Message::new(
                format!("{child_run_id}:open:user"),
                Role::User,
                task.to_owned(),
            ));
            // Stable ids so a resumed delegation does not append the opening again.
            let mut open_index = 0usize;
            for message in messages.iter_mut() {
                if message.is_ephemeral == Some(true) || message.role == Role::System {
                    continue;
                }
                if message.id != format!("{child_run_id}:open:user") {
                    message.id = format!("{child_run_id}:open:{open_index}");
                    open_index += 1;
                }
            }
            let mut persisted: std::collections::HashSet<_> = std::collections::HashSet::new();
            for message in messages.iter().filter(|message| {
                message.is_ephemeral != Some(true) && message.role != Role::System
            }) {
                let exists: i64 = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM messages WHERE id=? AND conversation_id=?)",
                )
                .bind(&message.id)
                .bind(&conv_id_str)
                .fetch_one(self.conversation.pool().as_ref())
                .await?;
                if exists == 0 {
                    self.conversation
                        .save_message(&conv_id_str, message)
                        .await?;
                }
                persisted.insert(message.id.clone());
            }

            // Build the child context: isolated conversation, workspace, incremented depth.
            // Use the sub-agent's own conv_id as its session_id so that tool calls
            // (sandbox approvals, usage metrics) are attributed to the sub-agent's
            // session rather than leaking into the main session.
            // Propagate ws_event_tx so nested delegations also stream events.
            let parent_ws_tx = parent_ctx.ws_event_tx.clone();
            let child_ctx = ToolExecutionContext {
                actor_id: agent_name.to_owned(),
                session_id: Some(conv_id_str.clone()),
                conversation_id: Some(conv_id_str.clone()),
                run_id: Some(child_run_id.clone()),
                delegation_depth: current_depth + 1,
                turn: crate::caller::Turn::Agent,
                permission_policy: parent_ctx.permission_policy,
                permission_task: parent_ctx.permission_task.clone(),
                workspace_override: Some(agent_workspace),
                root_run_id: parent_ctx.root_run_id.clone().or(parent_ctx.run_id.clone()),
                root_chat: parent_ctx.root_chat.clone().or_else(|| {
                    Some(RootChat {
                        session_id: parent_ctx.session_id.clone(),
                        conversation_id: parent_ctx.conversation_id.clone()?,
                    })
                }),
                parent_context: child_parent_context,
                ws_event_tx: parent_ws_tx.clone(),
            };

            Ok::<_, AppError>((
                scoped_ctx,
                provider,
                child_config,
                messages,
                persisted,
                child_ctx,
                parent_ws_tx,
                choice,
            ))
        }
        .await;
        let (
            scoped_ctx,
            provider,
            child_config,
            messages,
            persisted,
            child_ctx,
            parent_ws_tx,
            choice,
        ) = match setup {
            Ok(setup) => setup,
            Err(error) => {
                if let Some(hook) = &self.session_hook {
                    let _ = hook
                        .on_child_run_completed(&child_run_id, None, Some(&error.to_string()))
                        .await;
                }
                child_run_guard.disarm().await;
                return Err(error);
            }
        };
        let _write_scope = child_ctx
            .workspace_override
            .as_ref()
            .map(|path| write_scope_lock(&path.to_string_lossy()));
        let _write_scope = match _write_scope {
            Some(lock) => Some(lock.lock_owned().await),
            None => None,
        };

        let metadata = serde_json::to_value(Continuation {
            version: CONTINUATION_VERSION,
            agent: agent_name.to_owned(),
            task: task.to_owned(),
            conversation_id: conv_id_str.clone(),
            child_run_id: child_run_id.clone(),
            opening_ids: persisted.iter().cloned().collect(),
            model_override: child_config.model_override.clone(),
            allowed_tools: allowed.clone().unwrap_or_default(),
            deny_all_tools: allowed.as_ref().is_some_and(Vec::is_empty),
        })
        .map_err(|error| AppError::Agent(format!("invalid delegation continuation: {error}")))?;
        crate::approval_checkpoint::set_child_metadata(metadata.clone(), true);
        crate::approval_checkpoint::flush().await?;

        // Create a streaming channel for the delegate's react loop. If the
        // parent has a ws_event_tx, spawn a forwarder task that wraps each
        // child event in a DelegateEvent and sends it upstream. Otherwise
        // pass None so the loop runs silently (same as before).
        let child_event_tx = if let Some(ref ws_tx) = parent_ws_tx {
            let (child_tx, mut child_rx) = mpsc::channel::<StreamingEvent>(128);
            let ws_tx = ws_tx.clone();
            let delegate_conv_id = conv_id_str.clone();
            let delegate_agent_name = agent_name.to_owned();
            let depth = current_depth + 1;
            tokio::spawn(async move {
                while let Some(event) = child_rx.recv().await {
                    let inner = match event {
                        StreamingEvent::ChatChunk(chunk) => WsStreamEvent::ChatChunk {
                            run_id: String::new(),
                            conversation_id: delegate_conv_id.clone(),
                            chunk,
                        },
                        StreamingEvent::AssistantReset => WsStreamEvent::AssistantReset {
                            run_id: String::new(),
                            conversation_id: delegate_conv_id.clone(),
                        },
                        StreamingEvent::ToolStart {
                            tool_call_id,
                            tool_name,
                            args,
                        } => WsStreamEvent::ToolStart {
                            run_id: String::new(),
                            conversation_id: delegate_conv_id.clone(),
                            tool_call_id,
                            tool_name,
                            args,
                        },
                        StreamingEvent::ToolEnd {
                            tool_call_id,
                            tool_name,
                            result,
                            is_error,
                        } => WsStreamEvent::ToolEnd {
                            run_id: String::new(),
                            conversation_id: delegate_conv_id.clone(),
                            tool_call_id,
                            tool_name,
                            result,
                            is_error,
                        },
                    };
                    let delegate_event = WsStreamEvent::DelegateEvent {
                        delegate_conversation_id: delegate_conv_id.clone(),
                        agent_name: delegate_agent_name.clone(),
                        delegation_depth: depth,
                        inner: Box::new(inner),
                    };
                    if ws_tx.send(delegate_event).await.is_err() {
                        break;
                    }
                }
            });
            Some(child_tx)
        } else {
            None
        };

        let trace = crate::tracing::scope::current().map(|parent| {
            parent.child(crate::tracing::SpanStart {
                input_excerpt: Some(task),
                attributes: Some(serde_json::json!({
                    "agentName": agent_name,
                    "delegationDepth": current_depth + 1,
                    "resumed": continuation.is_some(),
                    "model": child_config.model_override.as_deref().unwrap_or(&choice.model),
                    "modelSource": choice.source,
                    "modelReason": choice.reason,
                })),
                attribution: crate::tracing::Attribution {
                    conversation_id: Some(conv_id_str.clone()),
                    agent_id: Some(agent_name.to_owned()),
                    ..Default::default()
                },
                ..crate::tracing::SpanStart::new(crate::tracing::SpanKind::Delegation, agent_name)
            })
        });
        if let Some(trace) = &trace {
            trace.bind_epoch(&epoch.id);
        }
        let delegation = async {
            let run = crate::approval_checkpoint::child_scope(
                metadata,
                with_tool_execution_context(
                    child_ctx,
                    crate::tracing::purpose::within(
                        crate::tracing::Purpose::Delegation,
                        Box::pin(run_react_loop(
                            provider.clone(),
                            registry,
                            scoped_ctx,
                            messages,
                            &child_config,
                            child_event_tx,
                            None,
                            trace.as_ref(),
                        )),
                    ),
                ),
            );
            run.await
        };
        let abort_watch = wait_for_delegation_abort(
            self.conversation.pool().clone(),
            child_run_id.clone(),
            parent_ctx.run_id.clone(),
        );
        let outcome = tokio::select! {
            biased;
            () = abort_watch => None,
            outcome = Box::pin(delegation) => Some(outcome),
        };
        let Some(outcome) = outcome else {
            child_run_guard.abort_now().await;
            let error = AppError::Agent(DELEGATION_ABORTED_REASON.to_owned());
            if let Some(trace) = &trace {
                trace.finish_error(Some(&error.to_string()));
            }
            return Err(error);
        };
        let result = outcome;
        self.safety
            .record_agent_outcome(agent_name, &conv_id_str, &result)
            .await;
        if let Some(trace) = &trace {
            if let Err(error) = &result {
                trace.finish_error(Some(&error.to_string()));
            }
        }
        if let Err(error) = &result {
            if let Some(hook) = &self.session_hook {
                let _ = hook
                    .on_child_run_completed(&child_run_id, None, Some(&error.to_string()))
                    .await;
            }
            child_run_guard.disarm().await;
        }
        let (response, all_messages, _timing) = result.map_err(|err| match err {
            AppError::ProviderFailed(failure) => {
                AppError::ProviderFailed(rushdino_common::ProviderFailure {
                    message: format!("{agent_name}'s model: {}", failure.message),
                    ..failure
                })
            }
            err => err,
        })?;

        let reported = response.content.clone();

        let opening_ids = persisted.into_iter().collect::<Vec<_>>();
        let complete_res = self
            .conversation
            .complete_turn(
                &conv_id_str,
                TurnCompletion {
                    notification_run: None,
                    run_output: None,
                    opening_ids: &opening_ids,
                    messages: &all_messages,
                    transcript: TranscriptPolicy::Append,
                },
                std::future::ready(Ok(None)),
            )
            .await;

        if let Err(error) = complete_res {
            if let Some(trace) = &trace {
                trace.finish_error(Some(&error.to_string()));
            }
            if let Some(hook) = &self.session_hook {
                let _ = hook
                    .on_child_run_completed(&child_run_id, None, Some(&error.to_string()))
                    .await;
            }
            child_run_guard.disarm().await;
            return Err(error);
        }

        if let Some(hook) = &self.session_hook {
            let _ = hook
                .on_child_run_completed(&child_run_id, Some(&reported), None)
                .await;
        }
        child_run_guard.disarm().await;
        if let Some(trace) = &trace {
            trace.finish_ok(Some(&response.content));
        }

        // Persist the task + outcome to the agent's memory log. Best-effort only.
        if let Err(e) = self.task_memory.append_task(&conv_id_str, task, &reported) {
            tracing::warn!(agent = agent_name, error = %e, "failed to write agent task log");
        }

        // Archive the agent conversation so it no longer appears in the active
        // sessions list. The conversation history is preserved for traceability.
        if let Err(e) = self.conversation.archive_conversation(&conv_id_str).await {
            tracing::warn!(
                agent = agent_name,
                conv_id = %conv_id_str,
                error = %e,
                "failed to archive agent conversation"
            );
        }

        Ok(reported)
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, sync::Weak};

    use sqlx::sqlite::SqliteConnectOptions;
    use sqlx::SqlitePool;
    use std::str::FromStr;

    use super::*;
    use crate::agent_manager::AgentTemplate;
    use rushdino_providers::CompletionsProvider;

    /// Constructs a dummy provider that will never be called in the error-path
    /// tests below. We use a completions provider with a non-resolvable URL so that
    /// if the code somehow reaches the network layer it fails fast instead of
    /// hanging. The tests exercise only the depth-limit and unknown-agent-name
    /// paths, both of which return errors before touching the provider.
    fn make_dummy_provider() -> Arc<Provider> {
        Arc::new(Provider::OpenRouter(CompletionsProvider::new(
            "http://localhost:0".to_owned(), // port 0 — will never connect
            "noop-model".to_owned(),
            Some("fixture-key".to_owned()),
            Some("openrouter".to_owned()),
        )))
    }

    /// Creates an in-memory SQLite pool for tests. Error-path tests never reach
    /// the conversation layer, so no migrations are needed.
    async fn make_test_pool() -> Arc<SqlitePool> {
        let opts = SqliteConnectOptions::from_str("sqlite::memory:").unwrap();
        let pool = Arc::new(SqlitePool::connect_with(opts).await.unwrap());
        rushdino_common::db::run_migrations(&pool).await.unwrap();
        pool
    }

    async fn make_tool_with_manager(dir: &std::path::Path) -> DelegateToAgentTool {
        use crate::agent_task_memory::AgentTaskMemory;

        let pool = make_test_pool().await;
        DelegateToAgentTool {
            agent_manager: Arc::new(AgentManager::new(dir.to_owned())),
            provider: make_dummy_provider(),
            config: AgentConfig::default(),
            // Dead weak references — tests do not reach run_react_loop.
            registry: Weak::new(),
            session_ctx: Weak::new(),
            skill_manager: Arc::new(crate::skill_manager::SkillManager::new(dir.join("skills"))),
            task_memory: Arc::new(AgentTaskMemory::new(dir.to_owned())),
            conversation: Arc::new(ConversationManager::new(pool.clone())),
            home_dir: dir.to_owned(),
            safety: crate::safety::test_safety().await,
            epochs: Arc::new(EpochStore::new(pool)),
            background_processes: crate::background_processes::BackgroundProcesses::new(
                dir.join("bg"),
            ),
            session_hook: None,
        }
    }

    #[tokio::test]
    async fn returns_error_for_unknown_agent() {
        let dir = std::env::temp_dir().join(format!("test-delegate-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let tool = make_tool_with_manager(&dir).await;

        let result = tool
            .execute(serde_json::json!({
                "agent_name": "nonexistent",
                "task": "do something"
            }))
            .await;

        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("unknown agent"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn the_same_write_scope_is_serialized_and_another_scope_is_not() {
        let shared = write_scope_lock("/tmp/rushdino-shared-write-scope");
        let held = shared.clone().lock_owned().await;
        let again = write_scope_lock("/tmp/rushdino-shared-write-scope");
        let other = write_scope_lock("/tmp/rushdino-other-write-scope");
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(200), other.lock())
                .await
                .is_ok(),
            "a different write scope waited"
        );
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(200), again.lock())
                .await
                .is_err(),
            "the same write scope ran beside the holder"
        );
        drop(held);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(200), again.lock())
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn respects_max_delegation_depth() {
        let dir = std::env::temp_dir().join(format!("test-depth-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let manager = Arc::new(AgentManager::new(dir.clone()));

        // Save a valid agent so the lookup succeeds; the depth check fires first.
        manager
            .save(&AgentTemplate {
                name: "researcher".to_owned(),
                description: "Researcher".to_owned(),
                system_prompt: "You are a researcher.".to_owned(),
                icon: None,
                tools: None,
                skills: None,
                color: None,
                model: None,
                inbox_enabled: false,
                claim_tags: None,
                temperament: None,
                model_tier: None,
                sandbox_policy: None,
            })
            .unwrap();

        let pool = make_test_pool().await;
        let tool = DelegateToAgentTool {
            agent_manager: manager,
            provider: make_dummy_provider(),
            config: AgentConfig::default(),
            // Dead weak references — tests do not reach run_react_loop.
            registry: Weak::new(),
            session_ctx: Weak::new(),
            skill_manager: Arc::new(crate::skill_manager::SkillManager::new(dir.join("skills"))),
            task_memory: Arc::new(crate::agent_task_memory::AgentTaskMemory::new(dir.clone())),
            conversation: Arc::new(ConversationManager::new(pool.clone())),
            home_dir: dir.clone(),
            safety: crate::safety::test_safety().await,
            epochs: Arc::new(EpochStore::new(pool)),
            background_processes: crate::background_processes::BackgroundProcesses::new(
                dir.join("bg"),
            ),
            session_hook: None,
        };

        // Set the context to the maximum depth already reached.
        let ctx = ToolExecutionContext {
            actor_id: "main".to_owned(),
            session_id: None,
            conversation_id: None,
            delegation_depth: MAX_DELEGATION_DEPTH,
            turn: crate::caller::Turn::Agent,
            permission_policy: crate::caller::PermissionPolicy::default(),
            permission_task: None,
            run_id: None,
            workspace_override: None,
            root_run_id: None,
            root_chat: None,
            parent_context: None,
            ws_event_tx: None,
        };

        let result = with_tool_execution_context(
            ctx,
            tool.execute(serde_json::json!({
                "agent_name": "researcher",
                "task": "find stuff"
            })),
        )
        .await;

        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("max delegation depth"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_tool_list_contract() {
        let none_result = parse_tool_list(&None);
        assert!(
            none_result.is_empty(),
            "None tools should mean unrestricted"
        );

        let csv_result = parse_tool_list(&Some("read, write, bash".to_owned()));
        assert!(csv_result.contains(&"read".to_owned()));
        assert!(csv_result.contains(&"write".to_owned()));
        assert!(csv_result.contains(&"bash".to_owned()));

        let base_tools_result = parse_tool_list(&Some("read".to_owned()));
        for base in AGENT_BASE_TOOLS {
            assert!(
                base_tools_result.contains(&base.to_string()),
                "base tool {base} should always be included"
            );
        }

        let no_duplicates_result = parse_tool_list(&Some("delegate, read".to_owned()));
        let delegate_count = no_duplicates_result
            .iter()
            .filter(|n| n.as_str() == "delegate")
            .count();
        assert_eq!(delegate_count, 1, "delegate should not be duplicated");
    }
}

#[cfg(test)]
#[path = "delegate_to_agent_tests.rs"]
mod checkpoint_tests;
