use std::{collections::HashSet, sync::Arc};

use rushdino_common::{
    models::{Message, Role},
    AppError, Result,
};
use rushdino_providers::types::ChatResponse;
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
            let bootstrap = format!("Initialize Project {}. Inspect its context, linked folders and Library, establish its glossary and working documents as needed, and report the initialization result. After initialization, reuse shared global specialist definitions when needed; never create agent definitions for this Project. The operator's task will follow separately.", binding.project_id);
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
        let template = self
            .turn
            .agent_manager
            .get(&binding.agent_id)
            .ok_or_else(|| AppError::Validation("Project PM template is missing".into()))?;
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
        fresh.layers.project_context =
            crate::project_context::snapshot(&requests.pool, &self.home_dir, &binding.project_id)
                .await?;
        let epoch = self
            .turn
            .epochs
            .conversation_epoch(
                &binding.session_id,
                crate::epoch::PromptVariant::AgentTurn,
                fresh,
            )
            .await?;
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
        let skills = epoch
            .snapshot
            .layers
            .skill_index()
            .into_iter()
            .map(|(_, entry)| entry)
            .collect::<Vec<_>>()
            .join("\n");
        let agent_prompt = format!(
            "{}\n\n## Skills\nUse `read` to open a listed skill's SKILL.md under {}/skills before following its workflow.\n{}\n\n{}",
            epoch.require_agent_prompt(&binding.agent_id)?,
            self.home_dir.display(),
            skills,
            rushdino_common::skills::WORKFLOW_ORCHESTRATION_SKILL,
        );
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
            let result = Message::new(call.id, Role::Tool, "[tool_error:interrupted] Execution ended before this tool's result was recorded. Its outcome is unknown. Inspect existing artifacts and command receipts before retrying side effects.");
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
        let result = match &self.spend {
            Some(spend) => {
                crate::spend::scoped(
                    crate::spend::SpendScope::new(
                        spend.clone(),
                        crate::spend::Origin::Inbox,
                        Some(binding.run_id.clone()),
                    ),
                    execute,
                )
                .await
            }
            None => execute.await,
        };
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
                    fresh.layers.project_context = crate::project_context::snapshot(
                        &requests.pool,
                        &self.home_dir,
                        &binding.project_id,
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
