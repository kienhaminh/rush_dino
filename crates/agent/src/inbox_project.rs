use std::{collections::HashSet, path::Path, sync::Arc};

use rushdino_common::{
    models::{Message, Role},
    AppError, Result,
};
use rushdino_providers::types::{ChatResponse, ThinkingLevel};
use sqlx::Row;
use tokio::sync::mpsc;

use crate::{
    agent_message_store::AgentMessage,
    agent_run_prompt::agent_run_messages,
    conversation_completion::{TranscriptPolicy, TurnCompletion},
    inbox_dispatcher::InboxDispatcher,
    project_requests::{ProjectRequests, ProjectRun},
    project_scope::ProjectScope,
    react_loop::run_react_loop,
    tools::{
        agent_turn::agent_turn_snapshot,
        bash::{with_tool_execution_context, ToolExecutionContext},
        delegate_to_agent::parse_tool_list,
    },
    tracing::{Attribution, SpanKind, SpanStart},
};

fn project_skill_guidance(tools: &[String], home_dir: &Path, skill_index: &str) -> String {
    if tools.iter().any(|tool| tool == "skill_search")
        && tools.iter().any(|tool| tool == "skill_load")
    {
        "## Skills\nUse `skill_search` to find relevant skills, then `skill_load` to load their instructions before following a workflow.".to_owned()
    } else {
        format!(
            "## Skills\nUse `read` to open a listed skill's SKILL.md under {}/skills before following its workflow.\n{}",
            home_dir.display(),
            skill_index
        )
    }
}

impl InboxDispatcher {
    pub(crate) async fn process_project_message(
        &self,
        requests: &Arc<ProjectRequests>,
        binding: ProjectRun,
        message: AgentMessage,
    ) -> Result<()> {
        let mut run = requests.runtime.get_run(&binding.run_id).await?;
        if run.state.is_terminal() {
            self.store.mark_processed(&message.id).await?;
            requests.publish_results().await?;
            return Ok(());
        }
        if binding.agent_id == "main" {
            return self
                .process_project_main_message(requests, binding, message, run)
                .await;
        }
        let pm = requests
            .team
            .pm(&binding.project_id)
            .await?
            .ok_or_else(|| AppError::Validation("Project has no assigned PM".into()))?;
        if pm.agent_id != binding.agent_id || pm.session_id != binding.session_id {
            return Err(AppError::Validation("Project PM assignment changed".into()));
        }
        let model = self
            .turn
            .agent_manager
            .get(&binding.agent_id)
            .and_then(|agent| agent.model)
            .unwrap_or_else(|| requests.model.clone());
        if run.provider != requests.provider || run.model != model {
            sqlx::query("UPDATE runtime_runs SET provider=?,model=? WHERE id=?")
                .bind(&requests.provider)
                .bind(model)
                .bind(&binding.run_id)
                .execute(requests.pool.as_ref())
                .await?;
            run = requests.runtime.get_run(&binding.run_id).await?;
        }
        requests
            .runtime
            .mark_running(&binding.run_id, "Project PM is handling the request.")
            .await?;
        if pm.state != "ready" {
            requests
                .team
                .set_pm_state(&binding.project_id, "initializing", None)
                .await?;
            let bootstrap = format!(
                "Initialize Project {}. Inspect its context, linked folders and Library, establish its glossary and working documents as needed, and report the initialization result. After initialization, reuse shared global specialist definitions when needed; never create agent definitions for this Project. The operator's task will follow separately.",
                binding.project_id
            );
            self.initialize_project_library(requests, &binding).await?;
            self.run_project_turn(requests, &binding, &run, "bootstrap", &bootstrap)
                .await?;
            requests
                .team
                .set_pm_state(&binding.project_id, "ready", None)
                .await?;
            sqlx::query("UPDATE project_requests SET bootstrap_completed=1 WHERE run_id=?")
                .bind(&binding.run_id)
                .execute(requests.pool.as_ref())
                .await?;
        }
        let response = self
            .run_project_turn(requests, &binding, &run, "task", &message.content)
            .await?;
        requests
            .runtime
            .mark_completed(&binding.run_id, &response.content)
            .await?;
        self.store.mark_processed(&message.id).await?;
        requests.publish_results().await?;
        if let Err(error) =
            self.task_memory
                .append_task(&binding.session_id, &message.content, &response.content)
        {
            tracing::warn!(%error, "Project PM task memory failed");
        }
        Ok(())
    }

    async fn process_project_main_message(
        &self,
        requests: &Arc<ProjectRequests>,
        binding: ProjectRun,
        message: AgentMessage,
        run: crate::runtime::RunSnapshot,
    ) -> Result<()> {
        let expected_session =
            crate::project_requests::project_main_session_id(&binding.project_id);
        if binding.session_id != expected_session
            || !requests
                .is_active_main_run(&binding.run_id, &binding.project_id, &expected_session)
                .await?
        {
            return Err(AppError::Validation(
                "Project request does not match its persisted Main coordinator run".into(),
            ));
        }
        requests
            .runtime
            .mark_running(&binding.run_id, "Main is coordinating the Project request.")
            .await?;
        let response = self
            .run_project_main_turn(requests, &binding, &run, &message.content)
            .await?;
        requests
            .runtime
            .mark_completed(&binding.run_id, &response.content)
            .await?;
        self.store.mark_processed(&message.id).await?;
        requests.publish_results().await?;
        if let Err(error) =
            self.task_memory
                .append_task(&binding.session_id, &message.content, &response.content)
        {
            tracing::warn!(%error, "Project Main task memory failed");
        }
        Ok(())
    }

    async fn run_project_main_turn(
        &self,
        requests: &ProjectRequests,
        binding: &ProjectRun,
        run: &crate::runtime::RunSnapshot,
        input: &str,
    ) -> Result<ChatResponse> {
        let registry = self
            .turn
            .registry
            .upgrade()
            .ok_or_else(|| AppError::Agent("tool registry unavailable".into()))?;
        let session_ctx = self
            .turn
            .session_ctx
            .upgrade()
            .ok_or_else(|| AppError::Agent("session tools unavailable".into()))?;
        let scoped = Arc::new(session_ctx.for_project_main());
        let workspace = self
            .home_dir
            .join("agents")
            .join("main")
            .join("projects")
            .join(&binding.project_id)
            .join("workspace");
        tokio::fs::create_dir_all(&workspace).await?;

        let project_choice = sqlx::query(
            "SELECT model_selection,thinking_level FROM project_requests WHERE run_id=?",
        )
        .bind(&binding.run_id)
        .fetch_optional(requests.pool.as_ref())
        .await?
        .ok_or_else(|| AppError::Validation("Project request selection is missing".into()))?;
        let model_selection: String = project_choice.get("model_selection");
        let auto_model = match model_selection.as_str() {
            "auto" => true,
            "manual" => false,
            _ => {
                return Err(AppError::Validation(
                    "Project request has an invalid model selection".into(),
                ));
            }
        };
        let thinking_override: Option<String> = project_choice.get("thinking_level");
        let thinking_override = match thinking_override.as_deref() {
            Some(level) => Some(ThinkingLevel::parse(level).ok_or_else(|| {
                AppError::Validation("Project thinking override is invalid".into())
            })?),
            None => None,
        };

        let (provider, provider_name, model, routed_effort) =
            if let Some(background) = self.background.as_ref() {
                if let Some(profile_id) = run.fallback_profile_id.as_deref() {
                    let choice = background.choose_pinned(profile_id, &run.model).await?;
                    let (model, effort) = if auto_model {
                        match background.route(input).await {
                            Some((tier, effort)) => {
                                let tier = choice.provider.cap_tier(tier, &choice.model);
                                (choice.provider.resolve_tier(tier).model, Some(effort))
                            }
                            None => (choice.model.clone(), None),
                        }
                    } else {
                        (choice.model.clone(), None)
                    };
                    (choice.provider, choice.provider_name, model, effort)
                } else if auto_model {
                    let choice = background.choose(input, None).await;
                    (
                        choice.provider,
                        choice.provider_name,
                        choice.model,
                        choice.effort,
                    )
                } else {
                    (
                        self.turn.provider.clone(),
                        run.provider.clone(),
                        run.model.clone(),
                        None,
                    )
                }
            } else {
                (
                    self.turn.provider.clone(),
                    run.provider.clone(),
                    run.model.clone(),
                    None,
                )
            };
        if provider_name != run.provider || model != run.model {
            sqlx::query("UPDATE runtime_runs SET provider=?,model=? WHERE id=?")
                .bind(&provider_name)
                .bind(&model)
                .bind(&binding.run_id)
                .execute(requests.pool.as_ref())
                .await?;
        }
        let config = crate::engine::AgentConfig {
            model_override: Some(model.clone()),
            thinking_level: routed_effort
                .or(thinking_override)
                .unwrap_or_else(|| self.turn.config.thinking_level.clone()),
            ..self.turn.config.clone()
        };
        let history = self
            .turn
            .conversation
            .context_messages(&binding.session_id, &format!("{}/{}", run.provider, model))
            .await?;
        let fresh = self
            .project_main_snapshot(requests, binding, &scoped)
            .await?;
        let old = self
            .turn
            .epochs
            .conversation_binding(&binding.session_id)
            .await?;
        let started: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE id=? AND conversation_id=?)",
        )
        .bind(format!("project-input-{}-task", binding.run_id))
        .bind(&binding.session_id)
        .fetch_one(requests.pool.as_ref())
        .await?;
        let epoch = if !started
            && old.as_ref().is_some_and(|binding| {
                crate::system_prompt::needs_main_response_upgrade(&binding.epoch.snapshot.layers)
                    || crate::system_prompt::needs_safety_upgrade(&binding.epoch.snapshot.layers)
                    || crate::project_context::needs_instruction_upgrade(
                        &binding.epoch.snapshot.layers.project_context,
                    )
            }) {
            self.turn
                .epochs
                .rebind_conversation(
                    &binding.session_id,
                    crate::epoch::PromptVariant::Operator,
                    fresh,
                )
                .await?
        } else {
            self.turn
                .epochs
                .conversation_epoch(
                    &binding.session_id,
                    crate::epoch::PromptVariant::Operator,
                    fresh,
                )
                .await?
        };
        let row = sqlx::query("SELECT name,description,path FROM projects WHERE id=?")
            .bind(&binding.project_id)
            .fetch_one(requests.pool.as_ref())
            .await?;
        let context = serde_json::json!({
            "projectId":binding.project_id,
            "name":row.get::<String,_>("name"),
            "description":row.get::<String,_>("description"),
            "path":row.get::<String,_>("path"),
            "libraryPath":crate::library::managed_dir(&self.home_dir,&binding.project_id),
            "team":requests.team.members(&binding.project_id).await?
        });
        let tools = scoped
            .active_definitions()
            .into_iter()
            .map(|definition| definition.name)
            .collect::<Vec<_>>();
        let skill_index = epoch
            .snapshot
            .layers
            .skill_index()
            .into_iter()
            .map(|(_, entry)| entry)
            .collect::<Vec<_>>()
            .join("\n");
        let skill_guidance = project_skill_guidance(&tools, &self.home_dir, &skill_index);
        let selected_skills = requests
            .runtime
            .get_selected_skills(&binding.run_id)
            .await?;
        let selected_skills =
            crate::engine_assistant_runs::selected_skills_prompt(&selected_skills)
                .unwrap_or_default();
        let main_prompt = format!(
            "{}\n\n{}\n\n{}\n\n{}",
            epoch.snapshot.layers.full_prompt(),
            skill_guidance,
            selected_skills,
            rushdino_common::skills::WORKFLOW_ORCHESTRATION_SKILL,
        );
        let pins = crate::pinned_instructions::PinnedInstructions::new(
            requests.pool.clone(),
            self.turn.config.pinned_instructions_max_chars,
        )
        .brief(Some(&binding.project_id))
        .await;
        let mut messages = agent_run_messages(
            &main_prompt,
            &workspace,
            &tools,
            &[
                ("Project", Some(context.to_string())),
                (
                    "Project context",
                    Some(epoch.snapshot.layers.project_context.clone()),
                ),
                (crate::pinned_instructions::TITLE, pins),
                (
                    "Task history",
                    self.task_memory.load_task_log(&binding.session_id),
                ),
                (
                    "Studio",
                    studio_origin(requests, binding, &self.home_dir).await?,
                ),
            ],
        );
        let durable_history = self
            .turn
            .conversation
            .get_messages(&binding.session_id)
            .await?;
        let mut saved = durable_history
            .iter()
            .map(|message| message.id.clone())
            .collect::<HashSet<_>>();
        let input_id = format!("project-input-{}-task", binding.run_id);
        let resuming = saved.contains(&input_id);
        if resuming {
            if let Some(last) = durable_history.last().filter(|message| {
                message.role == Role::Assistant
                    && message.tool_calls.as_ref().is_none_or(Vec::is_empty)
            }) {
                return Ok(ChatResponse {
                    content: last.content.clone(),
                    tool_calls: Vec::new(),
                    rich_content: last.rich_content.clone(),
                    usage: None,
                    finish_reason: "stop".into(),
                    ttft_ms: None,
                    total_ms: None,
                    thinking: last.thinking.clone(),
                });
            }
        }
        messages.extend(
            history
                .into_iter()
                .filter(|message| message.role != Role::System),
        );
        let pending = messages
            .iter()
            .flat_map(|message| message.tool_calls.iter().flatten())
            .filter(|call| !saved.contains(&call.id))
            .cloned()
            .collect::<Vec<_>>();
        for call in pending {
            let result = Message::new(
                call.id,
                Role::Tool,
                "[tool_error:interrupted] Execution ended before this tool's result was recorded. Its outcome is unknown. Inspect existing artifacts and command receipts before retrying side effects.",
            );
            self.turn
                .conversation
                .save_message(&binding.session_id, &result)
                .await?;
            saved.insert(result.id.clone());
            messages.push(result);
        }
        if !resuming {
            let user = Message::new(input_id, Role::User, input.to_owned());
            self.turn
                .conversation
                .save_message(&binding.session_id, &user)
                .await?;
            saved.insert(user.id.clone());
            messages.push(user);
        }
        let opening = crate::epoch::history_ids(&messages);
        let trace = self.turn.spans.root(SpanStart {
            input_excerpt: Some(input),
            attribution: Attribution {
                conversation_id: Some(binding.origin_conversation_id.clone()),
                project_id: Some(binding.project_id.clone()),
                agent_id: Some("main".into()),
                ..Default::default()
            },
            ..SpanStart::new(SpanKind::Request, "Project Main")
        });
        trace.bind_epoch(&epoch.id);
        sqlx::query("UPDATE runtime_runs SET trace_id=? WHERE id=?")
            .bind(&trace.trace_id)
            .bind(&binding.run_id)
            .execute(requests.pool.as_ref())
            .await?;
        let (tx, rx) = mpsc::channel(128);
        let forwarder = tokio::spawn(crate::engine_assistant_runs::forward_runtime_events(
            requests.runtime.clone(),
            binding.run_id.clone(),
            binding.origin_conversation_id.clone(),
            rx,
            None,
        ));
        let ctx = ToolExecutionContext {
            actor_id: "main".into(),
            session_id: Some(binding.session_id.clone()),
            conversation_id: Some(binding.session_id.clone()),
            run_id: Some(binding.run_id.clone()),
            delegation_depth: 0,
            workspace_override: Some(workspace.clone()),
            root_run_id: Some(binding.run_id.clone()),
            root_chat: Some(crate::tools::bash::RootChat {
                session_id: binding
                    .origin_session_id
                    .clone()
                    .or_else(|| Some(binding.origin_conversation_id.clone())),
                conversation_id: binding.origin_conversation_id.clone(),
            }),
            parent_context: Some(format!("Main coordinating Project {}", binding.project_id)),
            ws_event_tx: None,
        };
        let checkpoint = Arc::new(crate::project_checkpoint::ProjectCheckpoint {
            conversation: self.turn.conversation.clone(),
            actor_id: "main".into(),
            session_id: binding.session_id.clone(),
            runtime: requests.runtime.clone(),
            run_id: binding.run_id.clone(),
            saved: tokio::sync::Mutex::new(saved),
        });
        let execute = crate::project_scope::within(
            Some(ProjectScope::Project(binding.project_id.clone())),
            with_tool_execution_context(
                ctx,
                crate::project_checkpoint::within(
                    checkpoint,
                    Box::pin(run_react_loop(
                        provider.clone(),
                        registry,
                        scoped.clone(),
                        messages,
                        &config,
                        Some(tx),
                        Some(&binding.run_id),
                        Some(&trace),
                    )),
                ),
            ),
        );
        let execute = crate::model_choice::with_provider(Some(provider), execute);
        let result = crate::tracing::purpose::within(
            crate::tracing::Purpose::Inbox,
            crate::safety::guarded::killable(self.safety.kill_switch.clone(), execute),
        )
        .await;
        let _ = forwarder.await;
        if let Err(error) = &result {
            trace.finish_error(Some(&error.to_string()));
        }
        let (response, all_messages, _) = result?;
        self.turn
            .conversation
            .complete_turn(
                &binding.session_id,
                TurnCompletion {
                    opening_ids: &opening,
                    messages: &all_messages,
                    transcript: TranscriptPolicy::Preserve {
                        suppressed_reply: None,
                    },
                },
                async {
                    Ok(Some((
                        crate::epoch::PromptVariant::Operator,
                        self.project_main_snapshot(requests, binding, &scoped)
                            .await?,
                    )))
                },
            )
            .await
            .inspect_err(|error| trace.finish_error(Some(&error.to_string())))?;
        trace.finish_ok(Some(&response.content));
        Ok(response)
    }

    async fn project_main_snapshot(
        &self,
        requests: &ProjectRequests,
        binding: &ProjectRun,
        scoped: &crate::tool_registry::SessionToolContext,
    ) -> Result<crate::epoch::EpochSnapshot> {
        crate::project_context::main_snapshot(
            &self.turn.config,
            self.turn.memory.as_ref(),
            self.turn.skill_manager.as_ref(),
            scoped,
            self.turn.agent_manager.list(),
            &requests.pool,
            &binding.project_id,
        )
        .await
    }

    async fn initialize_project_library(
        &self,
        requests: &ProjectRequests,
        binding: &ProjectRun,
    ) -> Result<()> {
        let managed = crate::library::managed_dir(&self.home_dir, &binding.project_id);
        for folder in ["specs", "uploads", "decisions", "research", "handoffs"] {
            tokio::fs::create_dir_all(managed.join(folder)).await?;
        }
        let glossary = managed.join("glossary.md");
        match tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(glossary)
            .await
        {
            Ok(mut file) => {
                use tokio::io::AsyncWriteExt;
                let name: String = sqlx::query_scalar("SELECT name FROM projects WHERE id=?")
                    .bind(&binding.project_id)
                    .fetch_one(requests.pool.as_ref())
                    .await?;
                file.write_all(
                    format!(
                        "# Glossary\n\nProject: {}\n\n## Terms\n",
                        name.replace('\n', " ")
                    )
                    .as_bytes(),
                )
                .await?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    async fn run_project_turn(
        &self,
        requests: &ProjectRequests,
        binding: &ProjectRun,
        run: &crate::runtime::RunSnapshot,
        phase: &str,
        input: &str,
    ) -> Result<ChatResponse> {
        let mut template = self
            .turn
            .agent_manager
            .get(&binding.agent_id)
            .ok_or_else(|| AppError::Validation("Project PM template is missing".into()))?;
        let is_bundled_rex = template.name == rushdino_common::starter_team::PROJECT_MANAGER.name
            && template.system_prompt
                == rushdino_common::starter_team::PROJECT_MANAGER.system_prompt
            && template.tools.as_deref()
                == Some(rushdino_common::starter_team::PROJECT_MANAGER.tools);
        if is_bundled_rex {
            template.system_prompt = rushdino_common::starter_team::LEGACY_PROJECT_MANAGER
                .system_prompt
                .to_owned();
            template.tools = Some(
                rushdino_common::starter_team::LEGACY_PROJECT_MANAGER
                    .tools
                    .to_owned(),
            );
        }
        if let Some(binding_epoch) = self
            .turn
            .epochs
            .conversation_binding(&binding.session_id)
            .await?
        {
            if binding_epoch.variant == crate::epoch::PromptVariant::AgentTurn {
                if let Some(captured) = binding_epoch
                    .epoch
                    .snapshot
                    .agents
                    .iter()
                    .find(|agent| agent.name == binding.agent_id)
                {
                    template.system_prompt = captured.system_prompt.clone();
                    if let Some(tools) = &captured.tools {
                        template.tools = Some(tools.join(", "));
                    }
                }
            }
        }
        let registry = self
            .turn
            .registry
            .upgrade()
            .ok_or_else(|| AppError::Agent("tool registry unavailable".into()))?;
        let session_ctx = self
            .turn
            .session_ctx
            .upgrade()
            .ok_or_else(|| AppError::Agent("session tools unavailable".into()))?;
        let allowed = parse_tool_list(&template.tools);
        let names: Vec<&str> = allowed.iter().map(String::as_str).collect();
        let scoped = Arc::new(session_ctx.for_project_pm(&names));
        let workspace = self
            .home_dir
            .join("agents")
            .join(&binding.agent_id)
            .join("projects")
            .join(&binding.project_id)
            .join("workspace");
        tokio::fs::create_dir_all(&workspace).await?;
        let history = self
            .turn
            .conversation
            .context_messages(
                &binding.session_id,
                &format!("{}/{}", run.provider, run.model),
            )
            .await?;
        let mut fresh = agent_turn_snapshot(&self.turn, &scoped).await;
        if let Some(agent) = fresh
            .agents
            .iter_mut()
            .find(|agent| agent.name == binding.agent_id)
        {
            agent.system_prompt = template.system_prompt.clone();
            agent.tools = Some(allowed.clone());
        }
        crate::project_context::fill_layers(
            &requests.pool,
            &self.home_dir,
            &binding.project_id,
            &mut fresh.layers,
        )
        .await?;
        let old = self
            .turn
            .epochs
            .conversation_binding(&binding.session_id)
            .await?;
        let started: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE id=? AND conversation_id=?)",
        )
        .bind(format!("project-input-{}-{phase}", binding.run_id))
        .bind(&binding.session_id)
        .fetch_one(requests.pool.as_ref())
        .await?;
        let epoch = if !started
            && old.as_ref().is_some_and(|binding| {
                crate::project_context::needs_instruction_upgrade(
                    &binding.epoch.snapshot.layers.project_context,
                )
            }) {
            self.turn
                .epochs
                .rebind_conversation(
                    &binding.session_id,
                    crate::epoch::PromptVariant::AgentTurn,
                    fresh,
                )
                .await?
        } else {
            self.turn
                .epochs
                .conversation_epoch(
                    &binding.session_id,
                    crate::epoch::PromptVariant::AgentTurn,
                    fresh,
                )
                .await?
        };
        let row = sqlx::query("SELECT name,description,path FROM projects WHERE id=?")
            .bind(&binding.project_id)
            .fetch_one(requests.pool.as_ref())
            .await?;
        let context = serde_json::json!({"projectId":binding.project_id,"name":row.get::<String,_>("name"),"description":row.get::<String,_>("description"),"path":row.get::<String,_>("path"),"libraryPath":crate::library::managed_dir(&self.home_dir,&binding.project_id),"pmAgentId":binding.agent_id,"team":requests.team.members(&binding.project_id).await?});
        let tools = scoped
            .active_definitions()
            .into_iter()
            .map(|d| d.name)
            .collect::<Vec<_>>();
        let skill_index = epoch
            .snapshot
            .layers
            .skill_index()
            .into_iter()
            .map(|(_, entry)| entry)
            .collect::<Vec<_>>()
            .join("\n");
        let skill_guidance = project_skill_guidance(&tools, &self.home_dir, &skill_index);
        let agent_prompt = [
            epoch.require_agent_prompt(&binding.agent_id)?,
            epoch.snapshot.layers.guidance.as_str(),
            &skill_guidance,
            rushdino_common::skills::WORKFLOW_ORCHESTRATION_SKILL,
        ]
        .into_iter()
        .filter(|part| !part.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
        let pins = crate::pinned_instructions::PinnedInstructions::new(
            requests.pool.clone(),
            self.turn.config.pinned_instructions_max_chars,
        )
        .brief(Some(&binding.project_id))
        .await;
        let mut messages = agent_run_messages(
            &agent_prompt,
            &workspace,
            &tools,
            &[
                ("Project", Some(context.to_string())),
                (
                    "Project context",
                    Some(epoch.snapshot.layers.project_context.clone()),
                ),
                (crate::pinned_instructions::TITLE, pins),
                (
                    "Task history",
                    self.task_memory.load_task_log(&binding.session_id),
                ),
            ],
        );
        let durable_history = self
            .turn
            .conversation
            .get_messages(&binding.session_id)
            .await?;
        let mut saved = durable_history
            .iter()
            .map(|m| m.id.clone())
            .collect::<HashSet<_>>();
        let input_id = format!("project-input-{}-{phase}", binding.run_id);
        let resuming = saved.contains(&input_id);
        if resuming {
            if let Some(last) = durable_history.last().filter(|message| {
                message.role == Role::Assistant
                    && message.tool_calls.as_ref().is_none_or(Vec::is_empty)
            }) {
                return Ok(ChatResponse {
                    content: last.content.clone(),
                    tool_calls: Vec::new(),
                    rich_content: last.rich_content.clone(),
                    usage: None,
                    finish_reason: "stop".into(),
                    ttft_ms: None,
                    total_ms: None,
                    thinking: last.thinking.clone(),
                });
            }
        }
        messages.extend(history.into_iter().filter(|m| m.role != Role::System));
        let pending = messages
            .iter()
            .flat_map(|message| message.tool_calls.iter().flatten())
            .filter(|call| !saved.contains(&call.id))
            .cloned()
            .collect::<Vec<_>>();
        for call in pending {
            let result = Message::new(
                call.id,
                Role::Tool,
                "[tool_error:interrupted] Execution ended before this tool's result was recorded. Its outcome is unknown. Inspect existing artifacts and command receipts before retrying side effects.",
            );
            self.turn
                .conversation
                .save_message(&binding.session_id, &result)
                .await?;
            saved.insert(result.id.clone());
            messages.push(result);
        }
        if !resuming {
            let user = Message::new(input_id, Role::User, input.to_owned());
            self.turn
                .conversation
                .save_message(&binding.session_id, &user)
                .await?;
            saved.insert(user.id.clone());
            messages.push(user);
        }
        let opening = crate::epoch::history_ids(&messages);
        let trace = self.turn.spans.root(SpanStart {
            input_excerpt: Some(input),
            attribution: Attribution {
                conversation_id: Some(binding.origin_conversation_id.clone()),
                project_id: Some(binding.project_id.clone()),
                agent_id: Some(binding.agent_id.clone()),
                ..Default::default()
            },
            ..SpanStart::new(SpanKind::Request, "Project PM")
        });
        trace.bind_epoch(&epoch.id);
        sqlx::query("UPDATE runtime_runs SET trace_id=? WHERE id=?")
            .bind(&trace.trace_id)
            .bind(&binding.run_id)
            .execute(requests.pool.as_ref())
            .await?;
        let (tx, rx) = mpsc::channel(128);
        let forwarder = tokio::spawn(crate::engine_assistant_runs::forward_runtime_events(
            requests.runtime.clone(),
            binding.run_id.clone(),
            binding.origin_conversation_id.clone(),
            rx,
            None,
        ));
        let (provider, config) = self
            .background_turn(
                &template,
                input,
                &crate::engine::AgentConfig {
                    model_override: Some(run.model.clone()),
                    ..self.turn.config.clone()
                },
            )
            .await;
        let ctx = ToolExecutionContext {
            actor_id: binding.agent_id.clone(),
            session_id: run.session_id.clone(),
            conversation_id: Some(binding.origin_conversation_id.clone()),
            run_id: Some(binding.run_id.clone()),
            delegation_depth: 0,
            workspace_override: Some(workspace),
            root_run_id: Some(binding.run_id.clone()),
            root_chat: None,
            parent_context: Some(format!(
                "Project {} coordinated by Main",
                binding.project_id
            )),
            ws_event_tx: None,
        };
        let checkpoint = Arc::new(crate::project_checkpoint::ProjectCheckpoint {
            conversation: self.turn.conversation.clone(),
            actor_id: binding.agent_id.clone(),
            session_id: binding.session_id.clone(),
            runtime: requests.runtime.clone(),
            run_id: binding.run_id.clone(),
            saved: tokio::sync::Mutex::new(saved),
        });
        let execute = crate::project_scope::within(
            Some(ProjectScope::Project(binding.project_id.clone())),
            with_tool_execution_context(
                ctx,
                crate::project_checkpoint::within(
                    checkpoint,
                    Box::pin(run_react_loop(
                        provider.clone(),
                        registry,
                        scoped.clone(),
                        messages,
                        &config,
                        Some(tx),
                        Some(&binding.run_id),
                        Some(&trace),
                    )),
                ),
            ),
        );
        let execute = crate::model_choice::with_provider(Some(provider), execute);
        let result = crate::tracing::purpose::within(
            crate::tracing::Purpose::Inbox,
            crate::safety::guarded::killable(self.safety.kill_switch.clone(), execute),
        )
        .await;
        let _ = forwarder.await;
        if let Err(error) = &result {
            trace.finish_error(Some(&error.to_string()));
        }
        let (response, all_messages, _) = result?;
        self.turn
            .conversation
            .complete_turn(
                &binding.session_id,
                TurnCompletion {
                    opening_ids: &opening,
                    messages: &all_messages,
                    transcript: TranscriptPolicy::Preserve {
                        suppressed_reply: None,
                    },
                },
                async {
                    let mut fresh = agent_turn_snapshot(&self.turn, &scoped).await;
                    crate::project_context::fill_layers(
                        &requests.pool,
                        &self.home_dir,
                        &binding.project_id,
                        &mut fresh.layers,
                    )
                    .await?;
                    Ok(Some((crate::epoch::PromptVariant::AgentTurn, fresh)))
                },
            )
            .await
            .inspect_err(|error| trace.finish_error(Some(&error.to_string())))?;
        trace.finish_ok(Some(&response.content));
        Ok(response)
    }
}

/// Tells Main that a request came from a Studio session, whose app it and the
/// teammates it delegates to reach with `studio_action` (ADR 0035), and gives
/// it the session's recent turns, which its own lane does not hold.
async fn studio_origin(
    requests: &ProjectRequests,
    binding: &ProjectRun,
    home: &Path,
) -> Result<Option<String>> {
    const RECENT_TURNS: usize = 10;
    const TURN_CHARS: usize = 2_000;
    let origin = &binding.origin_conversation_id;
    let Some(session) = crate::studios::StudioStore::new((*requests.pool).clone(), home.to_owned())
        .session_by_conversation(origin)
        .await?
    else {
        return Ok(None);
    };
    let current = format!("project-user-{}", binding.run_id);
    let turns = requests
        .conversation
        .get_messages(origin)
        .await?
        .into_iter()
        .filter(|message| {
            matches!(message.role, Role::User | Role::Assistant)
                && message.id != current
                && !message.content.trim().is_empty()
        })
        .collect::<Vec<_>>();
    let recent = turns[turns.len().saturating_sub(RECENT_TURNS)..]
        .iter()
        .map(|message| {
            let who = if message.role == Role::User {
                "Operator"
            } else {
                "Main"
            };
            let text: String = message.content.chars().take(TURN_CHARS).collect();
            format!("{who}: {text}")
        })
        .collect::<Vec<_>>();
    let mut cue = format!(
        "This request comes from the session of Studio `{}`, an app the operator works in. \
         Read its state and call its actions with `studio_action`; teammates you delegate \
         to can do the same.",
        session.studio_id
    );
    if !recent.is_empty() {
        cue.push_str("\n\nRecent turns of the Studio session, oldest first:\n");
        cue.push_str(&recent.join("\n"));
    }
    Ok(Some(cue))
}
