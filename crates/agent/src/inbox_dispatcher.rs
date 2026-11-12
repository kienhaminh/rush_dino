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
    agent_message_store::{AgentMessage, AgentMessageState, AgentMessageStore},
    agent_run_prompt::agent_run_messages,
    agent_task_memory::AgentTaskMemory,
    conversation_completion::{TranscriptPolicy, TurnCompletion},
    engine::AgentConfig,
    epoch::{history_ids, PromptVariant},
    react_loop::run_react_loop,
    tools::{
        agent_turn::{agent_turn_snapshot, AgentTurnCtx},
        bash::{with_tool_execution_context, ToolExecutionContext},
        delegate_to_agent::parse_tool_list,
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
    pub projects: Option<Arc<crate::project_requests::ProjectRequests>>,
    pub background: Option<crate::background_model::BackgroundModels>,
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
            projects: None,
            background: None,
        }
    }

    pub fn with_background(
        mut self,
        background: crate::background_model::BackgroundModels,
    ) -> Self {
        self.background = Some(background);
        self
    }

    /// The provider and config for an unattended turn of `template` on `input`.
    pub(crate) async fn background_turn(
        &self,
        template: &crate::agent_manager::AgentTemplate,
        input: &str,
        config: &AgentConfig,
    ) -> (Arc<rushdino_providers::Provider>, AgentConfig) {
        let Some(background) = &self.background else {
            let config = AgentConfig {
                model_override: crate::model_choice::model_override(template, &self.turn.provider)
                    .or_else(|| config.model_override.clone()),
                ..config.clone()
            };
            return (self.turn.provider.clone(), config);
        };
        let choice = background.choose(input, Some(template)).await;
        let config = AgentConfig {
            model_override: Some(choice.model),
            thinking_level: choice
                .effort
                .unwrap_or_else(|| config.thinking_level.clone()),
            ..config.clone()
        };
        (choice.provider, config)
    }

    pub fn with_projects(
        mut self,
        projects: Arc<crate::project_requests::ProjectRequests>,
    ) -> Self {
        self.projects = Some(projects);
        self
    }

    pub(crate) fn start(
        self: Arc<Self>,
        engine: std::sync::Weak<crate::engine::AgentEngine>,
    ) -> InboxTask {
        let (stop, mut stopped) = tokio::sync::watch::channel(false);
        let task = tokio::spawn(async move {
            if let Some(projects) = &self.projects {
                if let Err(error) = projects.recover().await {
                    tracing::warn!(%error, "Project requests recovery failed");
                }
            }
            let mut heartbeat = time::interval(Duration::from_secs(HEARTBEAT_INTERVAL_SECS));
            let limit = Arc::new(tokio::sync::Semaphore::new(4));
            let mut workers = tokio::task::JoinSet::<(String, Result<()>)>::new();
            let mut active = HashSet::new();
            let mut worker_names = HashMap::<tokio::task::Id, String>::new();
            loop {
                tokio::select! {
                    _ = stopped.changed() => {
                        workers.abort_all();
                        while workers.join_next().await.is_some() {}
                        break;
                    }
                    _ = self.message_notify.notified() => {}
                    _ = heartbeat.tick() => {}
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
                let queue_keys = match self.pending_agents().await {
                    Ok(queue_keys) => queue_keys,
                    Err(error) => {
                        tracing::warn!(%error, "inbox dispatcher poll error");
                        continue;
                    }
                };
                if let Some(engine) = engine.upgrade() {
                    if let Err(error) = engine.dispatch_project_results().await {
                        tracing::warn!(%error, "Project result synthesis dispatch failed");
                    }
                }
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
            self.fail_message(&message, error).await?;
        }
        Ok(())
    }

    async fn fail_message(&self, message: &str, error: &str) -> Result<()> {
        self.store.mark_failed(message, error).await?;
        if let Some(projects) = &self.projects {
            if let Some(binding) = projects.for_message(message).await? {
                projects.runtime.mark_failed(&binding.run_id, error).await?;
                if projects
                    .team
                    .pm(&binding.project_id)
                    .await?
                    .is_some_and(|pm| pm.state != "ready")
                {
                    projects
                        .team
                        .set_pm_state(&binding.project_id, "failed", Some(error))
                        .await?;
                }
                projects.publish_results().await?;
            }
        }
        Ok(())
    }

    async fn pending_agents(&self) -> Result<Vec<String>> {
        if let Some(projects) = &self.projects {
            projects.publish_results().await?;
        }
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
                enabled
                    .contains(&agent_id)
                    .then(|| row.get::<String, _>("queue_key"))
            })
            .collect::<Vec<_>>();
        if self.projects.is_some() {
            let project_main_queues: Vec<String> = sqlx::query_scalar(
                "SELECT DISTINCT m.queue_key FROM agent_messages m \
                 JOIN project_requests q ON q.message_id=m.id \
                 JOIN runtime_run_projects rp ON rp.run_id=q.run_id \
                 JOIN runtime_runs r ON r.id=rp.run_id \
                 WHERE m.state='pending' AND m.to_agent='main' \
                   AND rp.agent_id='main' AND r.source='project_main' \
                   AND r.state NOT IN ('completed','failed','aborted')",
            )
            .fetch_all(self.turn.conversation.pool().as_ref())
            .await?;
            queue_keys.extend(project_main_queues);
        }
        queue_keys.sort();
        queue_keys.dedup();
        Ok(queue_keys)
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
            if self.safety.kill_switch.engaged() {
                break;
            }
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
            let processed = self
                .safety
                .kill_switch
                .guard(Box::pin(self.process_message(
                    &agent_id,
                    queue_key,
                    message.clone(),
                )))
                .await;
            self.safety
                .record_agent_outcome(&agent_id, &message.id, &processed)
                .await;
            if let Err(err) = processed {
                self.fail_message(&message.id, &err.to_string()).await?;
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

    async fn process_message(
        &self,
        agent_name: &str,
        queue_key: &str,
        message: AgentMessage,
    ) -> Result<()> {
        if let Some(projects) = &self.projects {
            if let Some(binding) = projects.for_message(&message.id).await? {
                return Box::pin(self.process_project_message(projects, binding, message)).await;
            }
        }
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
                ..self.turn.config.clone()
            };
            (provider, config, identity)
        } else {
            let (provider, config) = self
                .background_turn(&template, &message.content, &self.turn.config)
                .await;
            (provider, config, None)
        };

        let agent_workspace = self
            .home_dir
            .join("agents")
            .join(agent_name)
            .join("workspace");
        std::fs::create_dir_all(&agent_workspace)
            .map_err(|e| AppError::Agent(format!("failed to create agent workspace: {e}")))?;

        let conv_id = crate::agent_message_store::inbox_conversation_id(agent_name, queue_key);
        self.turn
            .conversation
            .create_agent_conversation_with_id(&conv_id, &format!("{agent_name}: inbox"))
            .await?;
        let mut fresh = agent_turn_snapshot(&self.turn, &session_ctx.for_main()).await;
        crate::dreaming::records::add_agent_guidance(
            self.turn.conversation.pool().as_ref(),
            None,
            true,
            &mut fresh,
        )
        .await?;
        let epoch = self
            .turn
            .epochs
            .conversation_epoch(&conv_id, PromptVariant::AgentTurn, fresh)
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
        .brief(None)
        .await;
        let mut messages = agent_run_messages(
            epoch.require_agent_prompt(agent_name)?,
            &agent_workspace,
            &tool_names,
            &[
                (
                    "Your Task History",
                    self.task_memory.load_task_log(agent_name),
                ),
                (crate::pinned_instructions::TITLE, pins),
            ],
        );

        let user_content = format!(
            "You received an inter-agent inbox message.\n\n\
             From: {}\n\
             Message ID: {}\n\
             Received At: {}\n\n\
             Message:\n{}\n\n\
             Your final answer is delivered to {} as your reply automatically. \
             Do not message them (`rushdino agent message`) with thanks, an acknowledgement or a status update; \
             message an agent only with a deliverable, a blocking question or new work. \
             Be concise unless the message asks for detail.",
            message.from_agent, message.id, message.created_at, message.content, message.from_agent
        );
        messages.push(Message::new(
            Uuid::new_v4().to_string(),
            Role::User,
            user_content.clone(),
        ));
        let opening = history_ids(&messages);
        for opened in messages.iter().filter(|m| m.is_ephemeral != Some(true)) {
            self.turn
                .conversation
                .save_message(&conv_id, opened)
                .await?;
        }

        let child_ctx = ToolExecutionContext {
            actor_id: agent_name.to_owned(),
            session_id: Some(conv_id.clone()),
            conversation_id: Some(conv_id.clone()),
            run_id: None,
            delegation_depth: 0,
            turn: crate::caller::Turn::Agent,
            permission_policy: message.permission_policy,
            permission_task: message.permission_task.clone(),
            workspace_override: Some(agent_workspace),
            root_run_id: None,
            root_chat: None,
            parent_context: Some(format!(
                "Inbox message from {} ({})",
                message.from_agent, message.id
            )),
            ws_event_tx: None,
        };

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
        trace.bind_epoch(&epoch.id);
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
                    None,
                    None,
                    Some(&trace),
                )),
            ),
        );
        let result = crate::tracing::purpose::within(
            crate::tracing::Purpose::Inbox,
            crate::safety::guarded::killable(self.safety.kill_switch.clone(), run),
        )
        .await;
        if let Err(error) = &result {
            trace.finish_error(Some(&error.to_string()));
        }
        let (response, all_messages, _timing) = result?;

        self.turn
            .conversation
            .complete_turn(
                &conv_id,
                TurnCompletion {
                    notification_run: None,
                    opening_ids: &opening,
                    messages: &all_messages,
                    transcript: TranscriptPolicy::Append,
                },
                async {
                    let mut fresh = agent_turn_snapshot(&self.turn, &session_ctx.for_main()).await;
                    crate::dreaming::records::add_agent_guidance(
                        self.turn.conversation.pool().as_ref(),
                        None,
                        true,
                        &mut fresh,
                    )
                    .await?;
                    Ok(Some((PromptVariant::AgentTurn, fresh)))
                },
            )
            .await
            .inspect_err(|error| trace.finish_error(Some(&error.to_string())))?;
        trace.finish_ok(Some(&response.content));

        self.store.mark_processed(&message.id).await?;
        self.store
            .send(
                agent_name,
                &message.from_agent,
                &response.content,
                AgentMessageState::Processed,
                Some(&message.id),
            )
            .await?;

        if let Err(e) = self
            .task_memory
            .append_task(agent_name, &user_content, &response.content)
        {
            tracing::warn!(agent = agent_name, error = %e, "failed to write inbox task log");
        }

        if let Err(e) = self.turn.conversation.archive_conversation(&conv_id).await {
            tracing::warn!(
                agent = agent_name,
                conv_id = %conv_id,
                error = %e,
                "failed to archive inbox conversation"
            );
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

    fn turn_ctx(
        pool: &Arc<SqlitePool>,
        dir: &std::path::Path,
        provider: Arc<Provider>,
        registry: std::sync::Weak<ToolRegistry>,
        session_ctx: std::sync::Weak<SessionToolContext>,
    ) -> crate::tools::agent_turn::AgentTurnCtx {
        crate::tools::agent_turn::AgentTurnCtx {
            agent_manager: Arc::new(AgentManager::new(dir.to_owned())),
            conversation: Arc::new(ConversationManager::new(pool.clone())),
            provider,
            registry,
            session_ctx,
            memory: Arc::new(crate::memory::MemoryManager::new(dir.to_owned())),
            skill_manager: Arc::new(crate::skill_manager::SkillManager::new(dir.join("skills"))),
            config: AgentConfig::default(),
            epochs: Arc::new(crate::epoch::EpochStore::new(pool.clone())),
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

        Arc::new(Provider::Ollama(CompletionsProvider::new(
            format!("http://127.0.0.1:{port}"),
            "mock-model".to_owned(),
            None,
            Some("ollama".to_owned()),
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

    fn write_agent(dir: &std::path::Path, name: &str, inbox_enabled: bool) {
        let content = format!(
            "---\nname: {name}\ndescription: test agent\ntools: read, write\ninbox_enabled: {inbox_enabled}\n---\n\nYou are {name}. Reply briefly."
        );
        fs::write(dir.join(format!("{name}.md")), content).unwrap();
    }

    #[tokio::test]
    async fn poll_once_processes_pending_writer_message_and_creates_reply() {
        let pool = make_pool().await;
        let temp_dir =
            std::env::temp_dir().join(format!("inbox-dispatcher-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&temp_dir).unwrap();
        write_agent(&temp_dir, "writer", true);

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
            ),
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
        write_agent(&temp_dir, "writer", true);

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
                Arc::new(Provider::Ollama(CompletionsProvider::new(
                    "http://127.0.0.1:0".to_owned(),
                    "mock-model".to_owned(),
                    None,
                    Some("ollama".to_owned()),
                ))),
                std::sync::Weak::new(),
                std::sync::Weak::new(),
            ),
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
}
