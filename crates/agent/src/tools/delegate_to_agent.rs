use std::{
    path::PathBuf,
    sync::{Arc, Weak},
};

use async_trait::async_trait;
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

pub struct DelegateToAgentTool {
    pub project_team: Arc<crate::project_team::ProjectTeam>,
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

        // Read the task-local context once; used both for the depth guard and
        // to propagate session IDs into the child context.
        let parent_ctx = current_tool_execution_context().unwrap_or(ToolExecutionContext {
            actor_id: String::new(),
            session_id: None,
            conversation_id: None,
            run_id: None,
            delegation_depth: 0,
            turn: crate::caller::Turn::Agent,
            workspace_override: None,
            root_run_id: None,
            root_chat: None,
            parent_context: None,
            ws_event_tx: None,
        });
        let current_depth = parent_ctx.delegation_depth;

        // Enforce delegation depth limit to prevent infinite recursion.
        if current_depth >= MAX_DELEGATION_DEPTH {
            return Err(AppError::Agent(format!(
                "max delegation depth ({MAX_DELEGATION_DEPTH}) reached; cannot delegate to {agent_name}"
            )));
        }

        // Load the target agent's template (system prompt, description, etc.).
        let template = self
            .agent_manager
            .get(agent_name)
            .ok_or_else(|| AppError::Agent(format!("unknown agent: {agent_name}")))?;
        let project =
            crate::project_scope::current().and_then(|scope| scope.project_id().map(str::to_owned));
        if self.safety.kill_switch.engaged() {
            return Err(crate::safety::halted());
        }
        if self
            .safety
            .auto_pause
            .is_paused(crate::safety::ItemKind::Agent, agent_name)
            .await?
        {
            return Err(crate::safety::agent_paused(agent_name));
        }

        let project_actor = if let Some(project_id) = project.as_deref() {
            let run_id = parent_ctx.run_id.as_deref().ok_or_else(|| {
                AppError::Validation("Project delegation requires an active Project run".into())
            })?;
            if parent_ctx.delegation_depth != 0 {
                return Err(AppError::Validation(
                    "Only Main or an active legacy Project PM may delegate Project work".into(),
                ));
            }
            if parent_ctx.actor_id == "main" {
                let expected_session = crate::project_requests::project_main_session_id(project_id);
                if parent_ctx.session_id.as_deref() != Some(expected_session.as_str())
                    || parent_ctx.conversation_id.as_deref() != Some(expected_session.as_str())
                {
                    return Err(AppError::Validation(
                        "Project delegation requires Main's active Project coordinator".into(),
                    ));
                }
                Some((
                    None,
                    project_id.to_owned(),
                    run_id.to_owned(),
                    expected_session,
                ))
            } else {
                let pm = self
                    .project_team
                    .pm(project_id)
                    .await?
                    .filter(|pm| pm.agent_id == parent_ctx.actor_id && pm.state == "ready")
                    .ok_or_else(|| {
                        AppError::Validation(
                            "Project delegation requires Main or its active legacy PM".into(),
                        )
                    })?;
                if self
                    .project_team
                    .pm_for_run(project_id, &pm.agent_id, run_id)
                    .await?
                    .is_none()
                {
                    return Err(AppError::Validation(
                        "Legacy PM delegation requires its active Project run".into(),
                    ));
                }
                let parent_session = self
                    .project_team
                    .session_for_agent(project_id, &parent_ctx.actor_id)
                    .await?
                    .ok_or_else(|| {
                        AppError::Validation("legacy PM is outside this Project".into())
                    })?;
                Some((
                    Some(pm),
                    project_id.to_owned(),
                    run_id.to_owned(),
                    parent_session,
                ))
            }
        } else {
            None
        };

        // Upgrade the Weak<ToolRegistry> — the registry must still be alive.
        let registry = self
            .registry
            .upgrade()
            .ok_or_else(|| AppError::Agent("tool registry unavailable".to_owned()))?;
        let session_ctx = self
            .session_ctx
            .upgrade()
            .ok_or_else(|| AppError::Agent("session context unavailable".to_owned()))?;

        if project.is_some() {
            crate::team_ops::validate_capabilities(
                &registry,
                &self.skill_manager,
                template.tools.as_deref(),
                template.skills.as_deref(),
                true,
            )?;
        }

        let caller = parent_ctx.conversation_id.as_deref().ok_or_else(|| {
            AppError::Validation("delegation needs a calling conversation".to_owned())
        })?;
        let project_parent_session = project_actor
            .as_ref()
            .map(|(_, _, _, session_id)| session_id.as_str());
        let binding = self
            .epochs
            .conversation_binding(project_parent_session.unwrap_or(caller))
            .await?
            .ok_or_else(|| {
                AppError::Validation(format!("conversation {caller} has no bound epoch"))
            })?;
        let (mut epoch, variant) = (binding.epoch, binding.variant);
        let project_member =
            if let (Some(project_id), Some((legacy_pm, _, run_id, parent_session_id))) =
                (project.as_deref(), project_actor.as_ref())
            {
                Some(
                    self.project_team
                        .register_specialist(crate::project_team::ProjectAgentRegistration {
                            project_id,
                            legacy_pm: legacy_pm.as_ref(),
                            run_id,
                            actor_agent_id: &parent_ctx.actor_id,
                            actor_session_id: parent_session_id,
                            agent_id: agent_name,
                        })
                        .await?,
                )
            } else {
                None
            };
        let conv_id_str = project_member
            .as_ref()
            .map(|member| member.session_id.clone())
            .unwrap_or_else(|| agent_name.to_lowercase().replace(' ', "-"));
        // Only top-level delegations wait: a nested one waiting on a slot or on a session its
        // own ancestor holds would never be served.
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
        let session_guard = session_lock(&conv_id_str);
        let _session = if current_depth == 0 {
            Some(session_guard.lock().await)
        } else {
            session_guard.try_lock().ok()
        };
        self.conversation
            .create_agent_conversation_with_id(
                &conv_id_str,
                &format!("{agent_name}: {}", title_from(task)),
            )
            .await?;
        if let Some(project_id) = project.as_deref() {
            let bound = sqlx::query(
                "UPDATE conversations SET project_id=? WHERE id=? AND owner_id='local' AND kind='agent' AND source='agent' AND (project_id IS NULL OR project_id=?)",
            )
            .bind(project_id)
            .bind(&conv_id_str)
            .bind(project_id)
            .execute(self.conversation.pool().as_ref())
            .await?;
            if bound.rows_affected() != 1 {
                return Err(AppError::Conflict(
                    "Could not bind specialist conversation to Project".into(),
                ));
            }
        }
        let parent_session = project_parent_session
            .or(parent_ctx.session_id.as_deref())
            .or(parent_ctx.conversation_id.as_deref());
        let parent_run = parent_ctx.run_id.as_deref();
        if let Some(hook) = &self.session_hook {
            let _ = hook.on_session_created(&conv_id_str, parent_session).await;
        }

        let child_run_id = Uuid::new_v4().to_string();
        if let Some(hook) = &self.session_hook {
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
        }
        if project.is_some() && epoch.agent_prompt(agent_name).is_none() {
            let mut snapshot = epoch.snapshot.clone();
            snapshot.agents.push(crate::epoch::EpochAgent {
                name: template.name.clone(),
                system_prompt: template.system_prompt.clone(),
                tools: Some(parse_tool_list(&template.tools)),
            });
            snapshot.agents.sort_by(|a, b| a.name.cmp(&b.name));
            epoch = self
                .epochs
                .rebind_conversation(&conv_id_str, variant, snapshot)
                .await?;
        }

        // --- Per-agent tool scoping ---
        // Parse the template's `tools` field and create a filtered SessionToolContext.
        let allowed = parse_tool_list(&template.tools);
        let refs: Vec<&str> = allowed.iter().map(String::as_str).collect();
        let scoped_ctx = Arc::new(if project.is_some() {
            session_ctx.for_project_specialist(&refs)
        } else {
            session_ctx.for_teammate(&refs)
        });

        // --- Per-agent model override ---
        let provider =
            crate::model_choice::current_provider().unwrap_or_else(|| self.provider.clone());
        let child_config = match crate::model_choice::model_override(&template, &provider) {
            Some(model) => AgentConfig {
                model_override: Some(model),
                ..self.config.clone()
            },
            None => self.config.clone(),
        };

        // --- Per-agent workspace isolation ---
        let agent_workspace = match project.as_deref() {
            Some(project_id) => self
                .home_dir
                .join("agents")
                .join(agent_name)
                .join("projects")
                .join(project_id)
                .join("workspace"),
            None => self
                .home_dir
                .join("agents")
                .join(agent_name)
                .join("workspace"),
        };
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
        .brief(project.as_deref())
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
                (
                    "Project context",
                    project
                        .as_ref()
                        .map(|_| epoch.snapshot.layers.project_context.clone()),
                ),
                (crate::pinned_instructions::TITLE, pins),
            ],
        );

        let child_parent_context = Some(format!(
            "Delegated by parent agent. Task: {}",
            if task.len() > 500 { &task[..500] } else { task }
        ));

        // Keep global agent sessions stable and isolate each Project assignment by session.
        self.epochs
            .bind_conversation(&conv_id_str, &epoch.id, variant)
            .await?;

        messages.push(Message::new(
            Uuid::new_v4().to_string(),
            Role::User,
            task.to_owned(),
        ));
        // Persist the opening messages before the loop so they are visible
        // even if the react loop errors out.
        let mut persisted = std::collections::HashSet::new();
        for message in messages.iter().filter(|m| m.is_ephemeral != Some(true)) {
            self.conversation
                .save_message(&conv_id_str, message)
                .await?;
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
            session_id: if project.is_some() {
                parent_ctx.session_id.clone()
            } else {
                Some(conv_id_str.clone())
            },
            conversation_id: if project.is_some() {
                parent_ctx.conversation_id.clone()
            } else {
                Some(conv_id_str.clone())
            },
            run_id: if project.is_some() {
                parent_ctx.run_id.clone()
            } else {
                Some(child_run_id.clone())
            },
            delegation_depth: current_depth + 1,
            turn: crate::caller::Turn::Agent,
            workspace_override: Some(agent_workspace),
            root_run_id: parent_ctx.run_id.clone().or(parent_ctx.root_run_id.clone()),
            root_chat: parent_ctx.root_chat.clone().or_else(|| {
                Some(RootChat {
                    session_id: parent_ctx.session_id.clone(),
                    conversation_id: parent_ctx.conversation_id.clone()?,
                })
            }),
            parent_context: child_parent_context,
            ws_event_tx: parent_ws_tx.clone(),
        };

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
        let delegation = crate::safety::guarded::nested_killable(with_tool_execution_context(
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
        ));
        let result = self.safety.kill_switch.guard(delegation).await;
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

        let opening_ids = persisted.into_iter().collect::<Vec<_>>();
        let complete_res = self
            .conversation
            .complete_turn(
                &conv_id_str,
                TurnCompletion {
                    opening_ids: &opening_ids,
                    messages: &all_messages,
                    transcript: TranscriptPolicy::Append,
                },
                std::future::ready(Ok(None)),
            )
            .await;

        if let Err(error) = &complete_res {
            if let Some(trace) = &trace {
                trace.finish_error(Some(&error.to_string()));
            }
            if let Some(hook) = &self.session_hook {
                let _ = hook
                    .on_child_run_completed(&child_run_id, None, Some(&error.to_string()))
                    .await;
            }
            return Err(complete_res.unwrap_err());
        }

        if let Some(hook) = &self.session_hook {
            let _ = hook
                .on_child_run_completed(&child_run_id, Some(&response.content), None)
                .await;
        }
        if let Some(trace) = &trace {
            trace.finish_ok(Some(&response.content));
        }

        // Persist the task + outcome to the agent's memory log. Best-effort only.
        if let Err(e) = self
            .task_memory
            .append_task(&conv_id_str, task, &response.content)
        {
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

        Ok(response.content)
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
    /// tests below. We use `Provider::Ollama` with a non-resolvable URL so that
    /// if the code somehow reaches the network layer it fails fast instead of
    /// hanging. The tests exercise only the depth-limit and unknown-agent-name
    /// paths, both of which return errors before touching the provider.
    fn make_dummy_provider() -> Arc<Provider> {
        Arc::new(Provider::Ollama(CompletionsProvider::new(
            "http://localhost:0".to_owned(), // port 0 — will never connect
            "noop-model".to_owned(),
            None,
            Some("ollama".to_owned()),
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
            project_team: Arc::new(crate::project_team::ProjectTeam::new(
                pool.clone(),
                Arc::new(AgentManager::new(dir.to_owned())),
            )),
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
            project_team: Arc::new(crate::project_team::ProjectTeam::new(
                pool.clone(),
                manager.clone(),
            )),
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
            session_hook: None,
        };

        // Set the context to the maximum depth already reached.
        let ctx = ToolExecutionContext {
            actor_id: "main".to_owned(),
            session_id: None,
            conversation_id: None,
            delegation_depth: MAX_DELEGATION_DEPTH,
            turn: crate::caller::Turn::Agent,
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
