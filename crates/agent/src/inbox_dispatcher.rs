//! Background worker that auto-processes pending inter-agent inbox messages.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use sqlx::Row;
use tokio::time;
use uuid::Uuid;

use crate::{
    agent_manager::OversightLevel,
    agent_message_store::{AgentMessage, AgentMessageState, AgentMessageStore, SendMessageOptions},
    agent_run_prompt::agent_run_messages,
    agent_task_memory::AgentTaskMemory,
    conversation_completion::{TranscriptPolicy, TurnCompletion},
    engine::AgentConfig,
    engine_assistant_runs::history_ids,
    react_loop::run_react_loop,
    team_inbox::MAX_MISSION_HOPS,
    tool_registry::parse_tool_list,
    tools::{
        agent_turn::AgentTurnCtx,
        bash::{with_tool_execution_context, RootChat, ToolExecutionContext},
    },
    tracing::{Attribution, SpanKind, SpanStart},
};
use rushdino_common::{
    models::{Message, Role},
    AppError, Result,
};

pub const HEARTBEAT_INTERVAL_SECS: u64 = 15;

pub(crate) struct InboxTask {
    pub task: tokio::task::JoinHandle<()>,
    pub stop: tokio::sync::watch::Sender<bool>,
}

pub struct InboxDispatcher {
    pub turn: AgentTurnCtx,
    pub store: Arc<AgentMessageStore>,
    pub task_memory: Arc<AgentTaskMemory>,
    pub home_dir: PathBuf,
    pub message_notify: Arc<tokio::sync::Notify>,
    pub safety: Arc<crate::safety::Safety>,
    pub background: Option<crate::background_model::BackgroundModels>,
    pub runtime: Option<Arc<crate::runtime::AgentRuntime>>,
    main_wake: std::sync::Mutex<Option<std::sync::Weak<crate::engine::AgentEngine>>>,
}

impl InboxDispatcher {
    pub fn new(
        turn: AgentTurnCtx,
        store: Arc<AgentMessageStore>,
        task_memory: Arc<AgentTaskMemory>,
        home_dir: PathBuf,
        message_notify: Arc<tokio::sync::Notify>,
        safety: Arc<crate::safety::Safety>,
    ) -> Self {
        Self {
            turn,
            store,
            task_memory,
            home_dir,
            message_notify,
            safety,
            background: None,
            runtime: None,
            main_wake: std::sync::Mutex::new(None),
        }
    }

    pub fn with_runtime(mut self, runtime: Arc<crate::runtime::AgentRuntime>) -> Self {
        self.runtime = Some(runtime);
        self
    }

    pub(crate) fn set_engine(&self, engine: std::sync::Weak<crate::engine::AgentEngine>) {
        if let Ok(mut guard) = self.main_wake.lock() {
            *guard = Some(engine);
        }
    }

    pub(crate) fn notify(&self) {
        self.message_notify.notify_one();
    }

    fn has_engine(&self) -> bool {
        self.main_wake
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().and_then(std::sync::Weak::upgrade))
            .is_some()
    }

    pub fn with_background(
        mut self,
        background: crate::background_model::BackgroundModels,
    ) -> Self {
        self.background = Some(background);
        self
    }

    /// The provider and config for an unattended turn of `template`.
    pub(crate) async fn background_turn(
        &self,
        template: &crate::agent_manager::AgentTemplate,
        config: &AgentConfig,
    ) -> (Arc<rushdino_providers::Provider>, AgentConfig) {
        let thinking_level = template
            .effort
            .clone()
            .unwrap_or_else(|| config.thinking_level.clone());
        let Some(background) = &self.background else {
            let config = AgentConfig {
                model_override: crate::model_choice::model_override(template, &self.turn.provider)
                    .or_else(|| config.model_override.clone()),
                thinking_level,
                ..config.clone()
            };
            return (self.turn.provider.clone(), config);
        };
        let choice = background.choose(template).await;
        let config = AgentConfig {
            model_override: Some(choice.model),
            thinking_level,
            ..config.clone()
        };
        (choice.provider, config)
    }

    pub(crate) fn start(self: Arc<Self>) -> InboxTask {
        let (stop, mut stopped) = tokio::sync::watch::channel(false);
        let task = tokio::spawn(async move {
            let mut heartbeat = time::interval(Duration::from_secs(HEARTBEAT_INTERVAL_SECS));
            let limit = Arc::new(tokio::sync::Semaphore::new(4));
            let mut workers = tokio::task::JoinSet::<(String, Result<()>)>::new();
            let mut active = HashSet::new();
            let mut worker_names = HashMap::<tokio::task::Id, String>::new();
            loop {
                let mut heartbeat_fired = false;
                tokio::select! {
                    _ = stopped.changed() => {
                        workers.abort_all();
                        while workers.join_next().await.is_some() {}
                        break;
                    }
                    _ = self.message_notify.notified() => {}
                    _ = heartbeat.tick() => {
                        heartbeat_fired = true;
                    }
                    completed = workers.join_next_with_id(), if !workers.is_empty() => {
                        match completed {
                            Some(Ok((id, (name, result)))) => {
                                worker_names.remove(&id);
                                active.remove(&name);
                                if let Err(error) = result {
                                    tracing::warn!(%error, agent=%name, "inbox worker failed");
                                    if let Err(error) = self.fail_claimed_messages(&name, &error.to_string()).await { tracing::warn!(%error, "inbox failure recovery failed"); }
                                }
                            }
                            Some(Err(error)) => {
                                tracing::error!(%error, "inbox worker panicked");
                                if let Some(name) = worker_names.remove(&error.id()) {
                                    active.remove(&name);
                                    if let Err(error) = self.fail_claimed_messages(&name, "Inbox worker stopped unexpectedly; inspect existing artifacts before retrying.").await { tracing::warn!(%error, "inbox failure recovery failed"); }
                                }
                            }
                            None => {}
                        }
                    }
                }
                if heartbeat_fired {
                    if let Err(error) = self.tick_agent_loops().await {
                        tracing::warn!(%error, "agent loops heartbeat tick error");
                    }
                }
                let queue_keys = match self.pending_agents().await {
                    Ok(queue_keys) => queue_keys,
                    Err(error) => {
                        tracing::warn!(%error, "inbox dispatcher poll error");
                        continue;
                    }
                };
                for queue_key in queue_keys {
                    if !active.insert(queue_key.clone()) {
                        continue;
                    }
                    let dispatcher = self.clone();
                    let limit = limit.clone();
                    let worker_key = queue_key.clone();
                    let handle = workers.spawn(async move {
                        let result = async {
                            let _permit = limit
                                .acquire_owned()
                                .await
                                .map_err(|error| AppError::Agent(error.to_string()))?;
                            dispatcher.process_agent(&queue_key).await
                        }
                        .await;
                        (queue_key, result)
                    });
                    worker_names.insert(handle.id(), worker_key);
                }
            }
        });
        InboxTask { task, stop }
    }

    async fn fail_claimed_messages(&self, queue_key: &str, error: &str) -> Result<()> {
        let messages: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM agent_messages WHERE queue_key=? AND state='processing'",
        )
        .bind(queue_key)
        .fetch_all(self.turn.conversation.pool().as_ref())
        .await?;
        for message in messages {
            let snapshot = self.store.get(&message).await.ok().flatten();
            self.fail_message(&message, error).await?;
            if let Some(msg) = snapshot {
                if msg.to_agent != crate::agent_manager::MAIN_BOT_ID {
                    self.notify_main_of_teammate_failure(&msg.to_agent, &msg, error)
                        .await;
                }
            }
        }
        Ok(())
    }

    async fn fail_message(&self, message: &str, error: &str) -> Result<()> {
        if let Ok(Some(msg)) = self.store.get(message).await {
            if let Some(loop_id) = msg.loop_id.as_deref() {
                let store =
                    crate::agent_loops::AgentLoopStore::new(self.turn.conversation.pool().clone());
                let _ = store
                    .finish_run_by_message(
                        loop_id,
                        message,
                        "failed",
                        None,
                        Some(error),
                        chrono::Utc::now(),
                    )
                    .await;
            }
        }
        self.store.mark_failed(message, error).await?;
        Ok(())
    }

    async fn pending_agents(&self) -> Result<Vec<String>> {
        let pending = sqlx::query(
            "SELECT DISTINCT queue_key, to_agent FROM agent_messages WHERE state='pending'",
        )
        .fetch_all(self.turn.conversation.pool().as_ref())
        .await?;
        let enabled: HashSet<String> = self
            .turn
            .agent_manager
            .list()
            .into_iter()
            .filter(|agent| agent.inbox_enabled)
            .map(|agent| agent.name)
            .collect();
        let mut queue_keys = pending
            .into_iter()
            .filter_map(|row| {
                let agent_id: String = row.get("to_agent");
                (agent_id == "main" || enabled.contains(&agent_id))
                    .then(|| row.get::<String, _>("queue_key"))
            })
            .collect::<Vec<_>>();
        queue_keys.sort();
        queue_keys.dedup();
        Ok(queue_keys)
    }

    pub async fn tick_agent_loops(&self) -> Result<usize> {
        let store = crate::agent_loops::AgentLoopStore::new(self.turn.conversation.pool().clone());
        store
            .dispatch_due_with_safety(
                self.turn.agent_manager.as_ref(),
                self.store.as_ref(),
                self.safety.as_ref(),
                self.background.as_ref(),
                chrono::Utc::now(),
            )
            .await
    }

    #[cfg(test)]
    async fn poll_once(&self) -> Result<()> {
        for queue_key in self.pending_agents().await? {
            self.process_agent(&queue_key).await?;
        }
        Ok(())
    }

    async fn process_agent(&self, queue_key: &str) -> Result<()> {
        loop {
            let Some(message) = self.store.claim_next_pending(queue_key).await? else {
                break;
            };
            let agent_id = message.to_agent.clone();
            if agent_id != "main"
                && self
                    .safety
                    .auto_pause
                    .is_paused(crate::safety::ItemKind::Agent, &agent_id)
                    .await?
            {
                self.store.requeue(&message.id).await?;
                break;
            }
            let mut processed =
                Box::pin(self.process_message(&agent_id, queue_key, message.clone())).await;
            if agent_id != crate::agent_manager::MAIN_BOT_ID {
                if let Err(err) = &processed {
                    if crate::run_recovery::is_transient_provider_error(err) {
                        tracing::info!(
                            agent = %agent_id,
                            message_id = %message.id,
                            error = %err,
                            "retrying teammate inbox message after transient provider error"
                        );
                        tokio::time::sleep(crate::run_recovery::transient_retry_delay()).await;
                        processed = Box::pin(self.process_message(
                            &agent_id,
                            queue_key,
                            message.clone(),
                        ))
                        .await;
                    }
                }
                self.safety
                    .record_agent_outcome(&agent_id, &message.id, &processed)
                    .await;
            }
            if let Err(err) = processed {
                let err_text = err.to_string();
                self.fail_message(&message.id, &err_text).await?;
                let _ = crate::bot_tasks::BotTaskStore::new(self.turn.conversation.pool().clone())
                    .sync_from_message(&message.id, crate::bot_tasks::BotTaskStatus::Blocked)
                    .await;
                self.notify_main_of_teammate_failure(
                    &agent_id,
                    &message,
                    &crate::run_recovery::humanize_error_summary(&err),
                )
                .await;
                tracing::warn!(
                    agent = %agent_id,
                    queue_key,
                    message_id = %message.id,
                    error = %err,
                    "inbox message processing failed"
                );
            }
        }
        Ok(())
    }

    async fn notify_main_of_teammate_failure(
        &self,
        agent_id: &str,
        message: &AgentMessage,
        error_summary: &str,
    ) {
        if agent_id == crate::agent_manager::MAIN_BOT_ID
            || message.hop_count >= MAX_MISSION_HOPS
            || (message.from_agent != crate::agent_manager::MAIN_BOT_ID
                && message.root_chat_conversation_id.is_none())
        {
            return;
        }
        let body = crate::run_recovery::build_teammate_blocker_message(
            agent_id,
            &message.content,
            error_summary,
        );
        let options = SendMessageOptions {
            from: agent_id.to_owned(),
            to: crate::agent_manager::MAIN_BOT_ID.to_owned(),
            content: body,
            state: AgentMessageState::Pending,
            kind: Some("blocker".to_owned()),
            root_chat_conversation_id: message
                .root_chat_conversation_id
                .clone()
                .or_else(|| Some(rushdino_common::models::DESKTOP_CONVERSATION_ID.to_owned())),
            root_run_id: message.root_run_id.clone(),
            mission_id: message.mission_id.clone(),
            hop_count: Some(message.hop_count.saturating_add(1)),
            permission_policy: Some(message.permission_policy),
            permission_task: message.permission_task.clone(),
            permission_verified: Some(false),
            ..Default::default()
        };
        match self.store.send_structured(options).await {
            Ok(_) => self.message_notify.notify_one(),
            Err(error) => tracing::warn!(
                agent = %agent_id,
                message_id = %message.id,
                %error,
                "failed to notify main of teammate inbox failure"
            ),
        }
    }

    async fn process_message(
        &self,
        agent_name: &str,
        queue_key: &str,
        message: AgentMessage,
    ) -> Result<()> {
        if agent_name == "main" {
            let engine = self
                .main_wake
                .lock()
                .ok()
                .and_then(|guard| guard.as_ref().and_then(std::sync::Weak::upgrade));
            let reply = if let Some(engine) = engine {
                engine.wake_main_from_inbox(&message).await?
            } else {
                String::new()
            };
            if let Some(loop_id) = message.loop_id.as_deref() {
                let store =
                    crate::agent_loops::AgentLoopStore::new(self.turn.conversation.pool().clone());
                let quiet = store
                    .get(loop_id)
                    .await
                    .ok()
                    .flatten()
                    .is_some_and(|l| l.quiet_if_empty)
                    && crate::agent_loops::is_quiet_reply(&reply);
                let status = if quiet { "quiet" } else { "completed" };
                let summary = if quiet {
                    None
                } else if reply.trim().is_empty() {
                    Some("Dispatched to Dino".to_owned())
                } else {
                    Some(crate::engine_bootstrap::title_from(&reply).to_owned())
                };
                let _ = store
                    .finish_run_by_message(
                        loop_id,
                        &message.id,
                        status,
                        summary.as_deref(),
                        None,
                        chrono::Utc::now(),
                    )
                    .await;
            }
            self.store.mark_processed(&message.id).await?;
            let _ = crate::bot_tasks::BotTaskStore::new(self.turn.conversation.pool().clone())
                .sync_from_message(&message.id, crate::bot_tasks::BotTaskStatus::Done)
                .await;
            return Ok(());
        }

        self.safety.check_spend_budget().await?;

        let template = self
            .turn
            .agent_manager
            .get(agent_name)
            .ok_or_else(|| AppError::Agent(format!("unknown agent: {agent_name}")))?;
        let registry = self
            .turn
            .registry
            .upgrade()
            .ok_or_else(|| AppError::Agent("tool registry unavailable".to_owned()))?;
        let session_ctx = self
            .turn
            .session_ctx
            .upgrade()
            .ok_or_else(|| AppError::Agent("session context unavailable".to_owned()))?;

        let allowed = parse_tool_list(&template.tools);
        let refs: Vec<&str> = allowed.iter().map(String::as_str).collect();
        let scoped_ctx = Arc::new(session_ctx.for_teammate(&refs));

        let bot_thinking = template
            .effort
            .clone()
            .unwrap_or_else(|| self.turn.config.thinking_level.clone());
        let (provider, child_config, identity) = if let Some(raw) =
            message.assignment_tier.as_deref()
        {
            let tier = rushdino_providers::ModelTier::parse(raw)
                .ok_or_else(|| AppError::Validation("invalid persisted assignment tier".into()))?;
            let profile_id = message.assignment_profile_id.as_deref().ok_or_else(|| {
                AppError::Validation("assignment is missing its provider profile".into())
            })?;
            let background = self.background.as_ref().ok_or_else(|| {
                AppError::Provider("assignment provider profile resolution unavailable".into())
            })?;
            let model = message.assignment_model.as_deref().ok_or_else(|| {
                AppError::Validation("assignment is missing its originating model".into())
            })?;
            let profile = background.assignment_pinned(profile_id, model).await?;
            let selected = crate::model_choice::resolve_delegation_model(&profile.provider, tier);
            let choice = background
                .assignment_pinned(profile_id, &selected.model)
                .await?;
            let identity = Some(choice.trace_identity());
            let provider = choice.provider;
            let config = AgentConfig {
                model_override: Some(selected.model),
                thinking_level: bot_thinking,
                ..self.turn.config.clone()
            };
            (provider, config, identity)
        } else if let (Some(pid), Some(pinned_model), Some(background)) = (
            template.profile_id.as_deref().filter(|s| !s.trim().is_empty()),
            template.model.as_deref().filter(|s| !s.trim().is_empty()),
            self.background.as_ref(),
        ) {
            let choice = background.assignment_pinned(pid, pinned_model).await?;
            let identity = Some(choice.trace_identity());
            let provider = choice.provider;
            let config = AgentConfig {
                model_override: Some(choice.model),
                thinking_level: bot_thinking,
                ..self.turn.config.clone()
            };
            (provider, config, identity)
        } else if let (Some(profile_id), Some(model)) = (
            message.assignment_profile_id.as_deref(),
            message.assignment_model.as_deref(),
        ) {
            if let Some(background) = self.background.as_ref() {
                let choice = background.assignment_pinned(profile_id, model).await?;
                let identity = Some(choice.trace_identity());
                let provider = choice.provider;
                let config = AgentConfig {
                    model_override: Some(choice.model),
                    thinking_level: bot_thinking,
                    ..self.turn.config.clone()
                };
                (provider, config, identity)
            } else {
                let (provider, config) = self.background_turn(&template, &self.turn.config).await;
                (provider, config, None)
            }
        } else if let (Some(pinned_model), Some(background)) = (
            template.model.as_deref().filter(|s| !s.trim().is_empty()),
            self.background.as_ref(),
        ) {
            if let Ok(selected) = background.selected_profile().await {
                let preview = background
                    .assignment_pinned(&selected.profile_id, pinned_model)
                    .await?;
                let effective_model = crate::model_choice::resolve_agent_model(
                    &template,
                    &preview.provider,
                )
                .model;
                let choice = background
                    .assignment_pinned(&selected.profile_id, &effective_model)
                    .await?;
                let identity = Some(choice.trace_identity());
                let provider = choice.provider;
                let config = AgentConfig {
                    model_override: Some(choice.model),
                    thinking_level: bot_thinking,
                    ..self.turn.config.clone()
                };
                (provider, config, identity)
            } else {
                let (provider, config) = self.background_turn(&template, &self.turn.config).await;
                (provider, config, None)
            }
        } else {
            let (provider, config) = self.background_turn(&template, &self.turn.config).await;
            (provider, config, None)
        };

        let agent_workspace = self
            .home_dir
            .join("agents")
            .join(agent_name)
            .join("workspace");
        std::fs::create_dir_all(&agent_workspace)
            .map_err(|e| AppError::Agent(format!("failed to create agent workspace: {e}")))?;
        // A turn on a Build Session's mission works in, and writes only to, the project folder.
        let (agent_workspace, workspace_fenced) = match crate::mission_folders::folder_for(
            self.turn.conversation.pool().as_ref(),
            message.mission_id.as_deref(),
        )
        .await?
        {
            Some(folder) => (folder, true),
            None => (agent_workspace, false),
        };
        let child_config = AgentConfig {
            max_iterations: crate::mission_folders::iteration_limit(
                workspace_fenced,
                child_config.max_iterations,
            ),
            ..child_config
        };

        let conv_id = crate::agent_message_store::inbox_conversation_id(agent_name, queue_key);
        self.turn
            .conversation
            .create_agent_conversation_with_id(&conv_id, &format!("{agent_name}: inbox"))
            .await?;
        let agent_guidance = crate::dreaming::records::agent_guidance_section(
            self.turn.conversation.pool().as_ref(),
            agent_name,
            true,
        )
        .await?;

        let tool_names: Vec<String> = scoped_ctx
            .active_definitions()
            .iter()
            .map(|d| d.name.clone())
            .collect();
        let pins = crate::pinned_instructions::PinnedInstructions::new(
            self.turn.conversation.pool().clone(),
            self.turn.config.pinned_instructions_max_chars,
        )
        .brief()
        .await;
        let baseline_oversight = template.oversight;
        let requested_oversight = message
            .oversight_override
            .as_deref()
            .and_then(OversightLevel::parse);
        let effective_oversight = match (baseline_oversight, requested_oversight) {
            (Some(base), Some(req)) => {
                if req.is_stricter_or_equal(base) {
                    Some(req)
                } else {
                    Some(base)
                }
            }
            (Some(base), None) => Some(base),
            (None, Some(req)) => Some(req),
            (None, None) => None,
        };
        let extra_proof = message
            .expected_proof
            .as_deref()
            .filter(|v| !v.trim().is_empty())
            .map(|v| ("Expected Proof", Some(v.to_owned())));
        let extra_boundaries = message
            .boundaries
            .as_deref()
            .filter(|v| !v.trim().is_empty())
            .map(|v| ("Task Boundaries", Some(v.to_owned())));
        let extra_artifacts = (!message.artifact_refs.is_empty()).then(|| {
            (
                "Attached Artifacts",
                Some(
                    message
                        .artifact_refs
                        .iter()
                        .map(|p| format!("- {p}"))
                        .collect::<Vec<_>>()
                        .join("\n"),
                ),
            )
        });
        let mut extra_sections: Vec<(&str, Option<String>)> = vec![
            (crate::pinned_instructions::TITLE, pins),
            ("Bot Memory", self.task_memory.load_bot_memory(agent_name)),
            (
                "Recent Task Log",
                self.task_memory.load_recent_task_log(agent_name, 2000),
            ),
        ];
        let loaded_skills: Vec<_> = template
            .skills
            .as_deref()
            .unwrap_or("")
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty() && !self.turn.skill_manager.is_disabled(name))
            .filter_map(|name| self.turn.skill_manager.load(name).ok())
            .collect();
        if !loaded_skills.is_empty() {
            let formatted = loaded_skills
                .iter()
                .map(|skill| format!("### {}\n{}", skill.name, skill.instructions.trim()))
                .collect::<Vec<_>>()
                .join("\n\n");
            extra_sections.push(("Assigned Skills", Some(formatted)));
        }
        if let Some(section) = extra_proof {
            extra_sections.push(section);
        }
        if let Some(section) = extra_boundaries {
            extra_sections.push(section);
        }
        if let Some(section) = extra_artifacts {
            extra_sections.push(section);
        }
        let provider_kind = format!("{:?}", provider.kind_and_auth().0).to_ascii_lowercase();
        let active_model = child_config
            .model_override
            .as_deref()
            .unwrap_or_else(|| provider.model());
        let model_key = format!("{provider_kind}/{active_model}");
        let mut prior_history = self
            .turn
            .conversation
            .context_messages_with_policy(&conv_id, &model_key, false)
            .await?;
        prior_history = crate::context::completed_tool_history(&prior_history);
        if let Some(last) = prior_history.last_mut() {
            last.cache_breakpoint = Some(true);
        }

        let mut prompt_messages = agent_run_messages(
            crate::agent_run_prompt::TeammateContract {
                system_prompt: &template.system_prompt,
                temperament: template.temperament.as_deref(),
                rules: template.rules.as_deref(),
                owns: template.owns.as_deref(),
                anti_jobs: template.anti_jobs.as_deref(),
                oversight: effective_oversight,
                proof_requirements: template.proof_requirements.as_deref(),
                guidance: (!agent_guidance.trim().is_empty()).then_some(agent_guidance.as_str()),
            },
            &agent_workspace,
            &tool_names,
            &extra_sections,
        );

        let reply_hint = if message.reply_to_message_id.is_some() {
            format!(
                "This is a reply to your earlier message. Continue only if follow-up work is truly needed; \
                 your final answer closes this turn and updates {} without re-opening a reply loop.",
                message.from_agent
            )
        } else {
            format!(
                "Your final answer is delivered back to {} as your reply automatically. \
                 Do not send a duplicate reply with `message_agent`; use `message_agent` only when \
                 you need to assign work to or ask a different teammate.",
                message.from_agent
            )
        };
        let user_content = format!(
            "You received an inter-agent inbox message.\n\n\
             From: {}\n\
             Kind: {}\n\
             Message ID: {}\n\
             Mission ID: {}\n\
             Received At: {}\n\n\
             Message:\n{}\n\n\
             {}\n\
             Be concise unless the message asks for detail.",
            message.from_agent,
            message.kind,
            message.id,
            message.mission_id.as_deref().unwrap_or("(none)"),
            message.created_at,
            message.content,
            reply_hint
        );
        let user_msg = Message::new(
            Uuid::new_v4().to_string(),
            Role::User,
            user_content.clone(),
        );
        self.turn
            .conversation
            .save_message(&conv_id, &user_msg)
            .await?;

        let system_msg = prompt_messages.remove(0);
        let mut messages = Vec::with_capacity(1 + prior_history.len() + prompt_messages.len() + 1);
        messages.push(system_msg);
        messages.extend(prior_history);
        messages.extend(prompt_messages);
        messages.push(user_msg);
        let opening = history_ids(&messages);

        let root_chat = message
            .root_chat_conversation_id
            .as_deref()
            .filter(|id| !id.trim().is_empty())
            .map(|conversation_id| RootChat {
                session_id: Some(conversation_id.to_owned()),
                conversation_id: conversation_id.to_owned(),
            });
        let span_name = format!("inbox: {agent_name}");
        let opener = match identity {
            Some(identity) => self.turn.spans.with_identity(identity),
            None => self
                .turn
                .spans
                .with_model(if message.assignment_tier.is_some() {
                    child_config.model_override.as_deref()
                } else {
                    template.model.as_deref()
                }),
        };
        let trace = opener.root(SpanStart {
            input_excerpt: Some(&message.content),
            attributes: Some(serde_json::json!({
                "messageId": message.id,
                "fromAgent": message.from_agent,
            })),
            attribution: Attribution {
                conversation_id: Some(conv_id.clone()),
                agent_id: Some(agent_name.to_owned()),
                ..Default::default()
            },
            ..SpanStart::new(SpanKind::Request, &span_name)
        });

        let (tracked_run_id, event_tx, forwarder) = if let Some(runtime) = self.runtime.as_ref() {
            let run_id = Uuid::new_v4().to_string();
            let registered = runtime
                .insert_assistant_run(
                    &run_id,
                    crate::runtime::AssistantRunParams {
                        session_id: &conv_id,
                        conversation_id: &conv_id,
                        title: &format!("{agent_name}: {}", crate::engine_bootstrap::title_from(&message.content)),
                        input_text: &message.content,
                        provider: &provider_kind,
                        model: active_model,
                        fallback_profile_id: template
                            .profile_id
                            .as_deref()
                            .or(message.assignment_profile_id.as_deref()),
                        origin: crate::runtime::RunOriginMetadata {
                            source: Some(format!("agent:{agent_name}")),
                        },
                        parent_session_id: message.root_chat_conversation_id.as_deref(),
                        parent_run_id: message.root_run_id.as_deref(),
                        selected_skills: &[],
                    },
                )
                .await
                .is_ok();
            if registered {
                let _ = runtime
                    .mark_running(&run_id, "Inbox message entered active execution.")
                    .await;
                let (tx, rx) = tokio::sync::mpsc::channel(64);
                let rt = runtime.clone();
                let rid = run_id.clone();
                let handle = tokio::spawn(async move {
                    crate::engine_assistant_runs::forward_runtime_events(rt, rid, rx).await;
                });
                (Some(run_id), Some(tx), Some(handle))
            } else {
                (None, None, None)
            }
        } else {
            (None, None, None)
        };

        let child_ctx = ToolExecutionContext {
            actor_id: agent_name.to_owned(),
            session_id: Some(conv_id.clone()),
            conversation_id: Some(conv_id.clone()),
            run_id: tracked_run_id.clone(),
            delegation_depth: 0,
            turn: crate::caller::Turn::Agent,
            permission_policy: message.permission_policy,
            permission_task: message
                .permission_verified
                .then(|| message.permission_task.clone())
                .flatten(),
            workspace_override: Some(agent_workspace),
            workspace_fenced,
            root_run_id: message.root_run_id.clone(),
            root_chat,
            parent_context: Some(format!(
                "Inbox message from {} ({})",
                message.from_agent, message.id
            )),
            mission_id: message.mission_id.clone(),
            hop_count: message.hop_count,
            permission_verified: message.permission_verified,
            oversight: effective_oversight,
        };

        let run = crate::model_choice::with_provider(
            Some(provider.clone()),
            with_tool_execution_context(
                child_ctx,
                Box::pin(run_react_loop(
                    provider,
                    registry,
                    scoped_ctx,
                    messages,
                    &child_config,
                    event_tx,
                    None,
                    Some(&trace),
                )),
            ),
        );
        let result =
            crate::tracing::purpose::within(crate::tracing::Purpose::Inbox, Box::pin(run)).await;
        if let Some(handle) = forwarder {
            let _ = handle.await;
        }
        if let Err(error) = &result {
            let msg = error.to_string();
            trace.finish_error(Some(&msg));
            if let (Some(runtime), Some(rid)) = (self.runtime.as_ref(), tracked_run_id.as_deref()) {
                let _ = runtime.mark_failed(rid, &msg).await;
            }
        }
        let (response, all_messages, _timing) = result?;
        if let (Some(runtime), Some(rid)) = (self.runtime.as_ref(), tracked_run_id.as_deref()) {
            let _ = runtime.mark_completed(rid, &response.content).await;
        }

        self.turn
            .conversation
            .complete_turn(
                &conv_id,
                TurnCompletion {
                    notification_run: None,
                    run_output: None,
                    opening_ids: &opening,
                    messages: &all_messages,
                    transcript: TranscriptPolicy::Preserve,
                },
            )
            .await
            .inspect_err(|error| trace.finish_error(Some(&error.to_string())))?;
        trace.finish_ok(Some(&response.content));

        self.store.mark_processed(&message.id).await?;
        let mut quiet_routine = false;
        if let Some(loop_id) = message.loop_id.as_deref() {
            let store =
                crate::agent_loops::AgentLoopStore::new(self.turn.conversation.pool().clone());
            let quiet = store
                .get(loop_id)
                .await
                .ok()
                .flatten()
                .is_some_and(|l| l.quiet_if_empty)
                && crate::agent_loops::is_quiet_reply(&response.content);
            quiet_routine = quiet;
            let status = if quiet { "quiet" } else { "completed" };
            let summary = if quiet {
                None
            } else {
                Some(crate::engine_bootstrap::title_from(&response.content))
            };
            let _ = store
                .finish_run_by_message(
                    loop_id,
                    &message.id,
                    status,
                    summary,
                    None,
                    chrono::Utc::now(),
                )
                .await;
        }
        if quiet_routine {
            return Ok(());
        }
        let synced_status = if effective_oversight == Some(OversightLevel::HandOver) {
            crate::bot_tasks::BotTaskStatus::Done
        } else {
            crate::bot_tasks::BotTaskStatus::Review
        };
        let _ = crate::bot_tasks::BotTaskStore::new(self.turn.conversation.pool().clone())
            .sync_from_message(&message.id, synced_status)
            .await;
        let sender_is_enabled_teammate = message.from_agent != crate::agent_manager::MAIN_BOT_ID
            && self
                .turn
                .agent_manager
                .get(&message.from_agent)
                .is_some_and(|agent| agent.inbox_enabled);
        let should_wake_sender = message.reply_to_message_id.is_none()
            && ((message.from_agent == "main" && self.has_engine())
                || (sender_is_enabled_teammate && message.hop_count < MAX_MISSION_HOPS));
        let reply_state = if should_wake_sender {
            AgentMessageState::Pending
        } else {
            AgentMessageState::Processed
        };
        let deliverable_to = if message.loop_id.is_some() {
            crate::team_ops::OPERATOR_ID.to_owned()
        } else {
            message.from_agent.clone()
        };
        let reply_opts = SendMessageOptions {
            from: agent_name.to_owned(),
            to: deliverable_to,
            content: response.content.clone(),
            state: reply_state,
            reply_to_message_id: Some(message.id.clone()),
            assignment_profile_id: message.assignment_profile_id.clone(),
            assignment_model: message.assignment_model.clone(),
            mission_id: message.mission_id.clone(),
            root_chat_conversation_id: message.root_chat_conversation_id.clone(),
            root_run_id: message.root_run_id.clone(),
            kind: Some("deliverable".to_owned()),
            hop_count: Some(message.hop_count.saturating_add(1)),
            permission_policy: Some(message.permission_policy),
            permission_task: message.permission_task.clone(),
            permission_verified: Some(message.permission_verified),
            ..Default::default()
        };
        self.store.send_structured(reply_opts).await?;

        if let Err(e) = self
            .task_memory
            .append_task(agent_name, &user_content, &response.content)
        {
            tracing::warn!(agent = agent_name, error = %e, "failed to write inbox task log");
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, str::FromStr, sync::Arc};

    use rushdino_providers::{CompletionsProvider, Provider};
    use sqlx::sqlite::SqliteConnectOptions;
    use sqlx::SqlitePool;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use crate::{
        agent_manager::AgentManager,
        agent_message_store::{AgentMessageState, AgentMessageStore},
        agent_task_memory::AgentTaskMemory,
        conversation::ConversationManager,
        engine::AgentConfig,
        tool_registry::{SessionToolContext, ToolRegistry},
    };

    use super::InboxDispatcher;

    async fn turn_ctx(
        pool: &Arc<SqlitePool>,
        dir: &std::path::Path,
        provider: Arc<Provider>,
        registry: std::sync::Weak<ToolRegistry>,
        session_ctx: std::sync::Weak<SessionToolContext>,
    ) -> crate::tools::agent_turn::AgentTurnCtx {
        let agent_manager = Arc::new(AgentManager::with_pool(pool.clone(), dir.to_owned()));
        agent_manager.hydrate().await.unwrap();
        crate::tools::agent_turn::AgentTurnCtx {
            agent_manager,
            conversation: Arc::new(ConversationManager::new(pool.clone())),
            provider,
            registry,
            session_ctx,
            memory: Arc::new(crate::memory::MemoryManager::new(dir.to_owned())),
            skill_manager: Arc::new(crate::skill_manager::SkillManager::new(dir.join("skills"))),
            config: AgentConfig::default(),
            spans: crate::tracing::SpanOpener::new(
                crate::tracing::TraceStore::disabled(pool.clone()),
                Default::default(),
            ),
        }
    }

    async fn spawn_sse_provider(response_text: &str) -> Arc<Provider> {
        let sse_body = format!(
            concat!(
                "data: {{\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"{}\"}},\"finish_reason\":null}}]}}\n\n",
                "data: {{\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"stop\"}}]}}\n\n",
                "data: [DONE]\n\n"
            ),
            response_text
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 8192];
            let _ = stream.read(&mut buf).await;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                sse_body.len(),
                sse_body
            );
            stream.write_all(response.as_bytes()).await.unwrap();
        });

        Arc::new(Provider::OpenRouter(CompletionsProvider::new(
            format!("http://127.0.0.1:{port}"),
            "mock-model".to_owned(),
            Some("fixture-key".to_owned()),
            Some("openrouter".to_owned()),
        )))
    }

    async fn make_pool() -> Arc<SqlitePool> {
        let opts = SqliteConnectOptions::from_str("sqlite::memory:")
            .unwrap()
            .foreign_keys(true);
        let pool = Arc::new(SqlitePool::connect_with(opts).await.unwrap());
        rushdino_common::db::run_migrations(&pool).await.unwrap();
        pool
    }

    async fn seed_agent(
        pool: &Arc<SqlitePool>,
        dir: &std::path::Path,
        name: &str,
        inbox_enabled: bool,
    ) {
        let manager = AgentManager::with_pool(pool.clone(), dir.to_owned());
        manager
            .save_bot(&crate::agent_manager::AgentTemplate {
                name: name.to_owned(),
                display_name: None,
                description: "test agent".to_owned(),
                system_prompt: format!("You are {name}. Reply briefly."),
                rules: None,
                icon: None,
                tools: Some("read, write".to_owned()),
                skills: None,
                color: None,
                avatar: None,
                profile_id: None,
                model: None,
                model_tier: None,
                effort: None,
                inbox_enabled,
                claim_tags: None,
                temperament: None,
                owns: None,
                anti_jobs: None,
                oversight: None,
                proof_requirements: None,
                space_owner: None,
                sandbox_policy: None,
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn poll_once_processes_pending_writer_message_and_creates_reply() {
        let pool = make_pool().await;
        let temp_dir =
            std::env::temp_dir().join(format!("inbox-dispatcher-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&temp_dir).unwrap();
        seed_agent(&pool, &temp_dir, "writer", true).await;

        let store = Arc::new(AgentMessageStore::new(pool.clone()));
        let original = store
            .send(
                "main",
                "writer",
                "Reply with 'da nhan'.",
                AgentMessageState::Pending,
                None,
            )
            .await
            .unwrap();

        let registry = Arc::new(ToolRegistry::new());
        let session_ctx = Arc::new(SessionToolContext::new(vec![]));
        let dispatcher = InboxDispatcher::new(
            turn_ctx(
                &pool,
                &temp_dir,
                spawn_sse_provider("da nhan").await,
                Arc::downgrade(&registry),
                Arc::downgrade(&session_ctx),
            )
            .await,
            store.clone(),
            Arc::new(AgentTaskMemory::new(temp_dir.clone())),
            temp_dir.clone(),
            Arc::new(tokio::sync::Notify::new()),
            crate::safety::test_safety().await,
        );

        dispatcher.poll_once().await.unwrap();

        let source = store.get(&original.id).await.unwrap().unwrap();
        assert_eq!(source.state, AgentMessageState::Processed);

        let all = store.list_all(10).await.unwrap();
        let reply = all
            .iter()
            .find(|message| message.reply_to_message_id.as_deref() == Some(original.id.as_str()))
            .expect("reply row should exist");
        assert_eq!(reply.from_agent, "writer");
        assert_eq!(reply.to_agent, "main");
        assert_eq!(reply.content, "da nhan");
        assert_eq!(reply.state, AgentMessageState::Processed);

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn poll_once_marks_failures_without_duplicate_reply() {
        let pool = make_pool().await;
        let temp_dir =
            std::env::temp_dir().join(format!("inbox-dispatcher-fail-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&temp_dir).unwrap();
        seed_agent(&pool, &temp_dir, "writer", true).await;

        let store = Arc::new(AgentMessageStore::new(pool.clone()));
        let original = store
            .send(
                "main",
                "writer",
                "Reply to this.",
                AgentMessageState::Pending,
                None,
            )
            .await
            .unwrap();

        let dispatcher = InboxDispatcher::new(
            turn_ctx(
                &pool,
                &temp_dir,
                Arc::new(Provider::OpenRouter(CompletionsProvider::new(
                    "http://127.0.0.1:0".to_owned(),
                    "mock-model".to_owned(),
                    Some("fixture-key".to_owned()),
                    Some("openrouter".to_owned()),
                ))),
                std::sync::Weak::new(),
                std::sync::Weak::new(),
            )
            .await,
            store.clone(),
            Arc::new(AgentTaskMemory::new(temp_dir.clone())),
            temp_dir.clone(),
            Arc::new(tokio::sync::Notify::new()),
            crate::safety::test_safety().await,
        );

        dispatcher.poll_once().await.unwrap();

        let source = store.get(&original.id).await.unwrap().unwrap();
        assert_eq!(source.state, AgentMessageState::Failed);
        assert!(source.failure_reason.is_some());

        let replies: Vec<_> = store
            .list_all(10)
            .await
            .unwrap()
            .into_iter()
            .filter(|message| message.reply_to_message_id.as_deref() == Some(original.id.as_str()))
            .collect();
        assert!(
            replies.is_empty(),
            "failed processing should not emit a reply row"
        );

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn poll_once_queues_blocker_message_to_main_when_teammate_fails() {
        let pool = make_pool().await;
        let temp_dir =
            std::env::temp_dir().join(format!("inbox-dispatcher-blocker-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&temp_dir).unwrap();
        seed_agent(&pool, &temp_dir, "writer", true).await;

        let store = Arc::new(AgentMessageStore::new(pool.clone()));
        let original = store
            .send_structured(crate::agent_message_store::SendMessageOptions {
                from: "main".to_owned(),
                to: "writer".to_owned(),
                content: "Check repo metrics and summarize.".to_owned(),
                state: AgentMessageState::Pending,
                root_chat_conversation_id: Some("desktop".to_owned()),
                root_run_id: Some("root-run-1".to_owned()),
                mission_id: Some("mission-1".to_owned()),
                ..Default::default()
            })
            .await
            .unwrap();

        let dispatcher = InboxDispatcher::new(
            turn_ctx(
                &pool,
                &temp_dir,
                Arc::new(Provider::OpenRouter(CompletionsProvider::new(
                    "http://127.0.0.1:0".to_owned(),
                    "mock-model".to_owned(),
                    Some("fixture-key".to_owned()),
                    Some("openrouter".to_owned()),
                ))),
                std::sync::Weak::new(),
                std::sync::Weak::new(),
            )
            .await,
            store.clone(),
            Arc::new(AgentTaskMemory::new(temp_dir.clone())),
            temp_dir.clone(),
            Arc::new(tokio::sync::Notify::new()),
            crate::safety::test_safety().await,
        );

        dispatcher.poll_once().await.unwrap();

        let source = store.get(&original.id).await.unwrap().unwrap();
        assert_eq!(source.state, AgentMessageState::Failed);

        let all = store.list_all(10).await.unwrap();
        let blocker = all
            .iter()
            .find(|message| {
                message.from_agent == "writer"
                    && message.to_agent == "main"
                    && message.kind == "blocker"
            })
            .expect("blocker message should be queued in main inbox");
        assert_eq!(
            blocker.root_chat_conversation_id.as_deref(),
            Some("desktop")
        );
        assert_eq!(blocker.mission_id.as_deref(), Some("mission-1"));
        assert!(blocker.content.contains("writer"));

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[tokio::test]
    async fn poll_once_retains_multi_turn_history_across_inbox_messages() {
        let pool = make_pool().await;
        let temp_dir =
            std::env::temp_dir().join(format!("inbox-multi-turn-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&temp_dir).unwrap();
        seed_agent(&pool, &temp_dir, "writer", true).await;

        let captured = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let captured_srv = captured.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            for idx in 1..=2 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 32768];
                let n = stream.read(&mut buf).await.unwrap();
                captured_srv
                    .lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&buf[..n]).into_owned());
                let sse_body = format!(
                    concat!(
                        "data: {{\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"turn-{}\"}},\"finish_reason\":null}}]}}\n\n",
                        "data: {{\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"stop\"}}]}}\n\n",
                        "data: [DONE]\n\n"
                    ),
                    idx
                );
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    sse_body.len(),
                    sse_body
                );
                stream.write_all(response.as_bytes()).await.unwrap();
            }
        });

        let provider = Arc::new(Provider::OpenRouter(CompletionsProvider::new(
            format!("http://127.0.0.1:{port}"),
            "mock-model".to_owned(),
            Some("fixture-key".to_owned()),
            Some("openrouter".to_owned()),
        )));
        let store = Arc::new(AgentMessageStore::new(pool.clone()));
        let registry = Arc::new(ToolRegistry::new());
        let session_ctx = Arc::new(SessionToolContext::new(vec![]));
        let dispatcher = InboxDispatcher::new(
            turn_ctx(
                &pool,
                &temp_dir,
                provider,
                Arc::downgrade(&registry),
                Arc::downgrade(&session_ctx),
            )
            .await,
            store.clone(),
            Arc::new(AgentTaskMemory::new(temp_dir.clone())),
            temp_dir.clone(),
            Arc::new(tokio::sync::Notify::new()),
            crate::safety::test_safety().await,
        );

        store
            .send(
                "main",
                "writer",
                "FIRST_TURN_SECRET_42",
                AgentMessageState::Pending,
                None,
            )
            .await
            .unwrap();
        dispatcher.poll_once().await.unwrap();

        store
            .send(
                "main",
                "writer",
                "SECOND_TURN_QUESTION",
                AgentMessageState::Pending,
                None,
            )
            .await
            .unwrap();
        dispatcher.poll_once().await.unwrap();

        {
            let requests = captured.lock().unwrap();
            assert_eq!(requests.len(), 2);
            assert!(
                requests[1].contains("FIRST_TURN_SECRET_42"),
                "second inbox turn must carry prior user message: {}",
                requests[1]
            );
            assert!(
                requests[1].contains("turn-1"),
                "second inbox turn must carry prior assistant reply: {}",
                requests[1]
            );
        }
        let archived: Option<String> =
            sqlx::query_scalar("SELECT archived_at FROM conversations WHERE id='inbox-writer'")
                .fetch_one(pool.as_ref())
                .await
                .unwrap();
        assert!(archived.is_none(), "peer bot conversation stays unarchived");

        let _ = fs::remove_dir_all(&temp_dir);
    }
}
