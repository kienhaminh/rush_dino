//! Assistant run submission, execution, and runtime event forwarding.
//!
//! Extracted from `engine.rs` to keep the main file focused on struct
//! definitions and construction.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};

use rushdino_common::{
    models::{Message, Role},
    Result,
};
use rushdino_providers::{types::ChatResponse, Provider};
use uuid::Uuid;

use crate::{
    engine::{AgentConfig, AssistantRunJob, AssistantRunOverrides, WsStreamEvent},
    engine_bootstrap::{title_from, user_message},
    react_loop::{run_react_loop, run_react_loop_streaming, StreamingEvent},
    runtime::{
        AgentRuntime, AssistantRunParams, RunCounts, RunDetail, RunListFilter, RunOriginMetadata,
        RunSnapshot,
    },
    tools::bash::{with_tool_execution_context, ToolExecutionContext},
};

struct PreparedTurn {
    messages: Vec<Message>,
    user_msg_id: String,
    epoch_id: Option<String>,
    is_telegram_group: bool,
    background: Option<crate::background_scope::BackgroundKind>,
}

impl crate::engine::AgentEngine {
    pub async fn submit_http_run(
        self: &Arc<Self>,
        session_id: &str,
        conversation_id: &str,
        user_input: &str,
    ) -> Result<(
        RunSnapshot,
        oneshot::Receiver<std::result::Result<crate::engine::AssistantRunOutput, String>>,
    )> {
        self.submit_local_http_run(session_id, conversation_id, user_input, false)
            .await
    }

    pub(crate) async fn submit_local_http_run(
        self: &Arc<Self>,
        session_id: &str,
        conversation_id: &str,
        user_input: &str,
        background: bool,
    ) -> Result<(
        RunSnapshot,
        oneshot::Receiver<std::result::Result<crate::engine::AssistantRunOutput, String>>,
    )> {
        self.submit_http_run_selected(
            session_id,
            conversation_id,
            user_input,
            background,
            AssistantRunOverrides::default(),
        )
        .await
    }

    pub async fn submit_http_run_with_overrides(
        self: &Arc<Self>,
        session_id: &str,
        conversation_id: &str,
        user_input: &str,
        overrides: AssistantRunOverrides,
    ) -> Result<(
        RunSnapshot,
        oneshot::Receiver<std::result::Result<crate::engine::AssistantRunOutput, String>>,
    )> {
        self.submit_http_run_selected(session_id, conversation_id, user_input, false, overrides)
            .await
    }

    async fn submit_http_run_selected(
        self: &Arc<Self>,
        session_id: &str,
        conversation_id: &str,
        user_input: &str,
        background: bool,
        overrides: AssistantRunOverrides,
    ) -> Result<(
        RunSnapshot,
        oneshot::Receiver<std::result::Result<crate::engine::AssistantRunOutput, String>>,
    )> {
        let conversation_id = conversation_id.to_owned();
        let conversation = self
            .conversation
            .get_owned_conversation("local", &conversation_id)
            .await?;
        if conversation.project_id.is_some()
            || (conversation.source == "background" && !background)
            || (background
                && (conversation.source != "background" || conversation.id != session_id))
            || (conversation.source == "desktop"
                && conversation.id != rushdino_common::models::DESKTOP_CONVERSATION_ID)
        {
            return Err(rushdino_common::AppError::Validation(
                "Historical chats are read-only; send work through Main".into(),
            ));
        }
        let provider = overrides.provider.as_ref().unwrap_or(&self.provider);
        let provider_name = overrides
            .provider_name
            .clone()
            .unwrap_or_else(|| self.provider_name.clone());
        let selected_model = overrides
            .model
            .clone()
            .unwrap_or_else(|| provider.model().to_owned());
        let (model, thinking_level_override) = if overrides
            .model_selection
            .unwrap_or(self.config.model_selection)
            == rushdino_common::config::ModelSelection::Auto
            && !background
        {
            self.route_model_effort_with_jev(user_input, provider)
                .await
                .map(|(model, effort)| (model, Some(effort)))
                .unwrap_or((selected_model, overrides.thinking_level))
        } else {
            (selected_model, overrides.thinking_level)
        };
        let (snapshot, start_now) = self
            .runtime
            .submit_assistant_run_with_origin(AssistantRunParams {
                session_id,
                conversation_id: &conversation_id,
                title: if background {
                    &conversation.title
                } else {
                    title_from(user_input)
                },
                input_text: user_input,
                provider: &provider_name,
                model: &model,
                fallback_profile_id: overrides.profile_id.as_deref(),
                origin: RunOriginMetadata {
                    source: background.then(|| "ui_action".into()),
                },
            })
            .await?;

        let (result_tx, result_rx) = oneshot::channel();
        self.pending_assistant_runs.lock().await.insert(
            snapshot.id.clone(),
            AssistantRunJob {
                run_id: snapshot.id.clone(),
                session_id: session_id.to_owned(),
                conversation_id,
                user_input: user_input.to_owned(),
                provider_override: overrides.provider,
                provider_name,
                model,
                thinking_level_override,
                ws_event_tx: None,
                completion_tx: Some(result_tx),
                task_id: None,
            },
        );

        if start_now {
            if let Some(job) = self
                .pending_assistant_runs
                .lock()
                .await
                .remove(&snapshot.id)
            {
                let engine = self.clone();
                tokio::spawn(async move {
                    engine.execute_assistant_run(job).await;
                });
            }
        }

        Ok((snapshot, result_rx))
    }

    pub async fn submit_ws_run(
        self: &Arc<Self>,
        session_id: &str,
        conversation_id: &str,
        user_input: &str,
        overrides: AssistantRunOverrides,
        event_tx: mpsc::Sender<WsStreamEvent>,
    ) -> Result<RunSnapshot> {
        let conversation_id = conversation_id.to_owned();
        let conversation = self
            .conversation
            .get_owned_conversation("local", &conversation_id)
            .await?;
        if conversation.project_id.is_some()
            || conversation.source == "background"
            || (conversation.source == "desktop"
                && conversation.id != rushdino_common::models::DESKTOP_CONVERSATION_ID)
        {
            return Err(rushdino_common::AppError::Validation(
                "Historical chats are read-only; send work through Main".into(),
            ));
        }
        let provider_name = overrides
            .provider_name
            .unwrap_or_else(|| self.provider_name.clone());
        let (model, thinking_level_override) = if overrides
            .model_selection
            .unwrap_or(self.config.model_selection)
            == rushdino_common::config::ModelSelection::Auto
        {
            if let Some((routed_model, routed_effort)) = self
                .route_model_effort_with_jev(
                    user_input,
                    overrides.provider.as_ref().unwrap_or(&self.provider),
                )
                .await
            {
                (routed_model, Some(routed_effort))
            } else {
                (
                    overrides
                        .model
                        .unwrap_or_else(|| self.provider.model().to_owned()),
                    overrides.thinking_level,
                )
            }
        } else {
            (
                overrides
                    .model
                    .unwrap_or_else(|| self.provider.model().to_owned()),
                overrides.thinking_level,
            )
        };
        let (snapshot, start_now) = self
            .runtime
            .submit_assistant_run_with_origin(AssistantRunParams {
                session_id,
                conversation_id: &conversation_id,
                title: title_from(user_input),
                input_text: user_input,
                provider: &provider_name,
                model: &model,
                fallback_profile_id: overrides.profile_id.as_deref(),
                origin: RunOriginMetadata::default(),
            })
            .await?;

        self.pending_assistant_runs.lock().await.insert(
            snapshot.id.clone(),
            AssistantRunJob {
                run_id: snapshot.id.clone(),
                session_id: session_id.to_owned(),
                conversation_id,
                user_input: user_input.to_owned(),
                provider_override: overrides.provider,
                provider_name,
                model,
                thinking_level_override,
                ws_event_tx: Some(event_tx),
                completion_tx: None,
                task_id: None,
            },
        );

        if start_now {
            if let Some(job) = self
                .pending_assistant_runs
                .lock()
                .await
                .remove(&snapshot.id)
            {
                let engine = self.clone();
                tokio::spawn(async move {
                    engine.execute_assistant_run(job).await;
                });
            }
        }

        Ok(snapshot)
    }

    pub async fn list_runs(&self, filter: RunListFilter) -> Result<Vec<RunSnapshot>> {
        self.runtime.list_runs(filter).await
    }

    pub async fn get_run_detail(&self, run_id: &str, event_limit: i64) -> Result<RunDetail> {
        self.runtime.get_run_detail(run_id, event_limit).await
    }

    pub async fn get_run(&self, run_id: &str) -> Result<RunSnapshot> {
        self.runtime.get_run(run_id).await
    }

    pub async fn wait_for_run(
        &self,
        run_id: &str,
        timeout: Duration,
        require_terminal: bool,
    ) -> Result<RunSnapshot> {
        self.runtime
            .wait_for_run(run_id, timeout, require_terminal)
            .await
    }

    pub async fn abort_run(&self, run_id: &str) -> Result<RunSnapshot> {
        let outcome = self.runtime.abort_run(run_id).await?;
        if outcome.removed_from_queue {
            if let Some(job) = self.pending_assistant_runs.lock().await.remove(run_id) {
                if let Some(tx) = job.completion_tx {
                    let _ = tx.send(Err("run aborted before execution started".to_owned()));
                }
            }
        }
        Ok(outcome.snapshot)
    }

    pub async fn list_session_runs(
        &self,
        conversation_id: &str,
        limit: i64,
    ) -> Result<Vec<RunSnapshot>> {
        self.runtime.list_session_runs(conversation_id, limit).await
    }

    pub async fn run_counts(&self) -> Result<RunCounts> {
        self.runtime.counts().await
    }

    pub(crate) async fn execute_assistant_run(self: Arc<Self>, mut job: AssistantRunJob) {
        loop {
            let run_id = job.run_id.clone();
            let session_id = job.session_id.clone();
            let conversation_id = job.conversation_id.clone();
            let user_input = job.user_input.clone();
            let provider_override = job.provider_override.clone();
            let model = job.model.clone();
            let thinking_level_override = job.thinking_level_override.clone();
            let ws_event_tx = job.ws_event_tx.clone();
            let conversation = match self.conversation.get_conversation(&conversation_id).await {
                Ok(conversation) => Some(conversation),
                Err(err) => {
                    tracing::warn!(run_id = %run_id, "run conversation lookup failed: {err}");
                    None
                }
            };
            let spend = match &job.task_id {
                Some(task_id) => crate::spend::SpendScope::new(
                    self.spend.clone(),
                    crate::spend::Origin::Task,
                    Some(task_id.clone()),
                ),
                None => crate::spend::SpendScope::new(
                    self.spend.clone(),
                    if conversation
                        .as_ref()
                        .is_some_and(|conversation| conversation.source == "background")
                    {
                        crate::spend::Origin::Background
                    } else {
                        crate::spend::Origin::Interactive
                    },
                    Some(conversation_id.clone()),
                ),
            };
            let scope = conversation
                .map(|conversation| crate::project_scope::of_conversation(conversation.project_id));
            let result = crate::spend::scoped(
                spend.clone(),
                crate::project_scope::within(
                    scope,
                    self.execute_assistant_with_runtime(
                        &run_id,
                        &session_id,
                        &conversation_id,
                        &user_input,
                        provider_override,
                        &job.provider_name,
                        &model,
                        thinking_level_override,
                        ws_event_tx.clone(),
                    ),
                ),
            )
            .await;
            let completion_tx = job.completion_tx.take();

            match result {
                Ok(response) => {
                    let snapshot = match self
                        .runtime
                        .mark_completed(&run_id, &response.content)
                        .await
                    {
                        Ok(snapshot) => snapshot,
                        Err(err) => {
                            tracing::error!(run_id = %run_id, error = %err, "failed to finalize completed run");
                            return;
                        }
                    };
                    if snapshot.state == crate::runtime::RunState::Completed {
                        if let Some(ws_event_tx) = ws_event_tx.as_ref() {
                            let _ = ws_event_tx
                                .send(WsStreamEvent::AssistantMessage {
                                    run_id: run_id.clone(),
                                    conversation_id: conversation_id.clone(),
                                    content: response.content.clone(),
                                    rich_content: response.rich_content.clone(),
                                    budget_exceeded: spend.warned(),
                                })
                                .await;
                        }
                    }
                    if let Some(tx) = completion_tx {
                        let _ = tx.send(if snapshot.state == crate::runtime::RunState::Completed {
                            Ok(crate::engine::AssistantRunOutput {
                                response,
                                budget_exceeded: spend.warned(),
                            })
                        } else {
                            Err(snapshot
                                .policy
                                .reason
                                .clone()
                                .unwrap_or_else(|| "run aborted".to_owned()))
                        });
                    }
                }
                Err(err) => {
                    let snapshot = match self.runtime.mark_failed(&run_id, &err.to_string()).await {
                        Ok(snapshot) => snapshot,
                        Err(persist_err) => {
                            tracing::error!(
                                run_id = %run_id,
                                error = %persist_err,
                                "failed to persist failed run state"
                            );
                            return;
                        }
                    };

                    if snapshot.state != crate::runtime::RunState::Aborted {
                        if let Some(ws_event_tx) = ws_event_tx.as_ref() {
                            let _ = ws_event_tx
                                .send(WsStreamEvent::Error {
                                    run_id: run_id.clone(),
                                    conversation_id: conversation_id.clone(),
                                    message: err.to_string(),
                                })
                                .await;
                        }
                    }

                    if let Some(tx) = completion_tx {
                        let message = if snapshot.state == crate::runtime::RunState::Aborted {
                            snapshot
                                .policy
                                .reason
                                .clone()
                                .unwrap_or_else(|| "run aborted".to_owned())
                        } else {
                            snapshot.error.clone().unwrap_or_else(|| err.to_string())
                        };
                        let _ = tx.send(Err(message));
                    }
                }
            }

            match self.runtime.finish_assistant_run(&run_id).await {
                Ok(Some(next_run_id)) => {
                    let Some(next_job) = self
                        .pending_assistant_runs
                        .lock()
                        .await
                        .remove(&next_run_id)
                    else {
                        return;
                    };
                    job = next_job;
                }
                Ok(None) => return,
                Err(err) => {
                    tracing::error!(run_id = %run_id, error = %err, "failed to advance session lane");
                    return;
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_assistant_with_runtime(
        &self,
        run_id: &str,
        session_id: &str,
        conversation_id: &str,
        user_input: &str,
        provider_override: Option<Arc<Provider>>,
        provider_name: &str,
        model: &str,
        thinking_level_override: Option<rushdino_providers::types::ThinkingLevel>,
        ws_event_tx: Option<mpsc::Sender<WsStreamEvent>>,
    ) -> Result<ChatResponse> {
        let provider = provider_override.unwrap_or_else(|| self.provider.clone());
        let auth_method_db = match provider.kind_and_auth().1 {
            rushdino_common::config::AuthMethod::ApiKey => "apikey",
            rushdino_common::config::AuthMethod::OAuth => "oauth",
            rushdino_common::config::AuthMethod::None => "none",
        };
        let turn_trace_id = self
            .runtime
            .get_run(run_id)
            .await
            .ok()
            .and_then(|snapshot| snapshot.trace_id)
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let trace = crate::tracing::TraceContext::new(
            self.tracer.clone(),
            turn_trace_id,
            Some(conversation_id.to_owned()),
            provider_name,
            model,
            auth_method_db,
            Some(user_input),
        );
        let prepared = crate::tracing::scope::within(
            Some(&trace),
            self.prepare_assistant_turn(conversation_id, user_input, provider_name, model),
        )
        .await;
        let PreparedTurn {
            messages,
            user_msg_id,
            epoch_id,
            is_telegram_group,
            background,
        } = match prepared {
            Ok(prepared) => prepared,
            Err(err) => {
                trace.finish_error(Some(&err.to_string()));
                return Err(err);
            }
        };
        if let Some(epoch_id) = epoch_id.as_deref() {
            trace.bind_epoch(epoch_id);
        }
        let history_ids = crate::epoch::history_ids(&messages);

        let (internal_tx, internal_rx) = mpsc::channel(128);
        let runtime = self.runtime.clone();
        let run_id = run_id.to_owned();
        let conversation_id = conversation_id.to_owned();
        let run_id_for_events = run_id.clone();
        let conversation_id_for_events = conversation_id.clone();
        let ws_event_tx_clone = ws_event_tx.clone();
        let forwarder = tokio::spawn(async move {
            forward_runtime_events(
                runtime,
                run_id_for_events,
                conversation_id_for_events,
                internal_rx,
                ws_event_tx_clone,
            )
            .await;
        });

        let tool_context = ToolExecutionContext {
            actor_id: "main".to_owned(),
            session_id: Some(session_id.to_owned()),
            conversation_id: Some(conversation_id.to_owned()),
            run_id: Some(run_id.clone()),
            delegation_depth: 0,
            workspace_override: None,
            root_run_id: None,
            root_chat: None,
            parent_context: None,
            ws_event_tx: ws_event_tx.clone(),
        };

        let effective_config = AgentConfig {
            model_override: Some(model.to_owned()),
            thinking_level: thinking_level_override
                .unwrap_or_else(|| self.effective_thinking_level()),
            tool_selection: if is_telegram_group {
                rushdino_common::config::ToolSelection::Agent
            } else {
                self.config.tool_selection
            },
            ..self.config.clone()
        };
        let (tool_registry, session_ctx) = if is_telegram_group {
            self.telegram_group_tooling()
        } else if let Some(kind) = background {
            (
                self.tool_registry.clone(),
                Arc::new(self.background_tooling(kind)),
            )
        } else {
            (self.tool_registry.clone(), self.session_ctx.clone())
        };
        let result = if ws_event_tx.is_some() {
            with_tool_execution_context(
                tool_context,
                run_react_loop_streaming(
                    provider.clone(),
                    tool_registry,
                    session_ctx,
                    messages,
                    &effective_config,
                    internal_tx,
                    Some(run_id.as_str()),
                    Some(&trace),
                ),
            )
            .await
        } else {
            with_tool_execution_context(
                tool_context,
                run_react_loop(
                    provider,
                    tool_registry,
                    session_ctx,
                    messages,
                    &effective_config,
                    Some(internal_tx),
                    Some(run_id.as_str()),
                    Some(&trace),
                ),
            )
            .await
        };

        match &result {
            Ok((response, _, _)) => trace.finish_ok(Some(&response.content)),
            Err(err) => trace.finish_error(Some(&err.to_string())),
        }
        self.tracer
            .link_message(&trace.trace_id, &user_msg_id, &conversation_id)
            .await;
        let (response, all_messages, _timing) = result?;
        let _ = forwarder.await;
        let compacted = crate::epoch::history_compacted(&history_ids, &all_messages);
        if compacted {
            self.persist_compaction(&conversation_id, &history_ids, &user_msg_id, &all_messages)
                .await?;
        }
        crate::tracing::scope::within(
            Some(&trace),
            self.persist_assistant_turn(
                conversation_id.as_str(),
                &user_msg_id,
                &all_messages,
                &response,
                trace.as_ref(),
                is_telegram_group,
            ),
        )
        .await?;
        if epoch_id.is_some() {
            self.settle_conversation_epoch(&conversation_id, compacted)
                .await;
        }
        Ok(response)
    }

    async fn prepare_assistant_turn(
        &self,
        conversation_id: &str,
        user_input: &str,
        provider_name: &str,
        model: &str,
    ) -> Result<PreparedTurn> {
        let background = self.background_kind(conversation_id).await?;
        let is_telegram_group = self.is_telegram_group_conversation(conversation_id).await?;
        let mut messages = self
            .conversation
            .context_messages(conversation_id, &format!("{provider_name}/{model}"))
            .await?;

        // 1 rolling breakpoint on the last persisted history message.
        if let Some(last) = messages.last_mut() {
            last.cache_breakpoint = Some(true);
        }

        let epoch_id = if is_telegram_group {
            messages.insert(0, self.telegram_group_system_message());
            None
        } else {
            let epoch = self.conversation_epoch(conversation_id).await?;
            messages.insert(0, epoch.system_message());
            Some(epoch.id)
        };

        {
            let metadata = is_telegram_group
                .then(|| serde_json::from_str::<serde_json::Value>(user_input).ok())
                .flatten();
            let recall_query = metadata
                .as_ref()
                .and_then(|value| value["text"].as_str())
                .unwrap_or(user_input);
            let (graph_context, memory_context) = tokio::join!(
                self.build_graph_context_message(recall_query),
                self.build_memory_context_message(recall_query)
            );
            let mut ephemeral_parts = Vec::new();
            if let Some(graph_message) = graph_context {
                if !graph_message.content.trim().is_empty() {
                    ephemeral_parts.push(graph_message.content);
                }
            }
            if let Some(memory_message) = memory_context {
                if !memory_message.content.trim().is_empty() {
                    ephemeral_parts.push(memory_message.content);
                }
            }
            if !ephemeral_parts.is_empty() {
                let mut ephem_msg = Message::new(
                    uuid::Uuid::new_v4().to_string(),
                    Role::User,
                    ephemeral_parts.join("\n\n"),
                );
                ephem_msg.is_ephemeral = Some(true);
                messages.push(ephem_msg);
            }
        }

        let user_msg = user_message(user_input);
        self.conversation
            .save_message(conversation_id, &user_msg)
            .await?;
        self.maybe_ingest_message("conversation_message", &user_msg)
            .await;
        let user_msg_id = user_msg.id.clone();
        messages.push(user_msg);
        Ok(PreparedTurn {
            messages,
            user_msg_id,
            epoch_id,
            is_telegram_group,
            background,
        })
    }

    async fn persist_compaction(
        &self,
        conversation_id: &str,
        history_ids: &[String],
        user_msg_id: &str,
        all_messages: &[Message],
    ) -> Result<()> {
        let persisted = |m: &&Message| m.id == user_msg_id || history_ids.contains(&m.id);
        let summary = all_messages
            .iter()
            .filter(|m| !persisted(m))
            .find_map(crate::compaction::summary_of);
        let start = all_messages.iter().find(persisted);
        match (summary, start) {
            (Some(summary), Some(start)) => {
                self.conversation
                    .compact_context(conversation_id, summary, &start.id)
                    .await
            }
            _ => {
                tracing::warn!(
                    conversation_id,
                    "compaction kept no stored message; not persisted"
                );
                Ok(())
            }
        }
    }

    async fn persist_assistant_turn(
        &self,
        conversation_id: &str,
        user_msg_id: &str,
        all_messages: &[Message],
        response: &ChatResponse,
        trace: &crate::tracing::TraceContext,
        is_telegram_group: bool,
    ) -> Result<()> {
        let silent_group_turn = is_telegram_group
            && response.content.trim() == crate::engine::telegram_groups::TELEGRAM_SILENT;
        let start = all_messages
            .iter()
            .position(|m| m.id == user_msg_id)
            .map_or(all_messages.len(), |i| i + 1);
        for message in &all_messages[start..] {
            if message.is_ephemeral == Some(true) {
                continue;
            }
            if silent_group_turn
                && message.role == Role::Assistant
                && message.tool_calls.is_none()
                && message.content.trim() == crate::engine::telegram_groups::TELEGRAM_SILENT
            {
                continue;
            }
            self.conversation
                .save_message(conversation_id, message)
                .await?;
            self.maybe_ingest_message("conversation_message", message)
                .await;
            self.tracer
                .link_message(&trace.trace_id, &message.id, conversation_id)
                .await;
        }
        self.persist_usage_metric(conversation_id, response).await;
        Ok(())
    }
}

pub(crate) async fn forward_runtime_events(
    runtime: Arc<AgentRuntime>,
    run_id: String,
    conversation_id: String,
    mut internal_rx: mpsc::Receiver<StreamingEvent>,
    ws_event_tx: Option<mpsc::Sender<WsStreamEvent>>,
) {
    let mut streamed_output = String::new();
    while let Some(event) = internal_rx.recv().await {
        match event {
            StreamingEvent::ChatChunk(chunk) => {
                if !chunk.delta.is_empty() {
                    streamed_output.push_str(&chunk.delta);
                    let _ = runtime.record_output_text(&run_id, &streamed_output).await;
                }
                if let Some(ws_event_tx) = ws_event_tx.as_ref() {
                    let _ = ws_event_tx
                        .send(WsStreamEvent::ChatChunk {
                            run_id: run_id.clone(),
                            conversation_id: conversation_id.clone(),
                            chunk,
                        })
                        .await;
                }
            }
            StreamingEvent::AssistantReset => {
                if let Some(ws_event_tx) = ws_event_tx.as_ref() {
                    let _ = ws_event_tx
                        .send(WsStreamEvent::AssistantReset {
                            run_id: run_id.clone(),
                            conversation_id: conversation_id.clone(),
                        })
                        .await;
                }
            }
            StreamingEvent::ToolStart {
                tool_call_id,
                tool_name,
                args,
            } => {
                let _ = runtime
                    .mark_tool_started(
                        &run_id,
                        &tool_name,
                        Some(format!("Tool `{tool_name}` started execution.")),
                    )
                    .await;
                if let Some(ws_event_tx) = ws_event_tx.as_ref() {
                    let _ = ws_event_tx
                        .send(WsStreamEvent::ToolStart {
                            run_id: run_id.clone(),
                            conversation_id: conversation_id.clone(),
                            tool_call_id,
                            tool_name,
                            args,
                        })
                        .await;
                }
            }
            StreamingEvent::ToolEnd {
                tool_call_id,
                tool_name,
                result,
                is_error,
            } => {
                let _ = runtime
                    .mark_tool_finished(
                        &run_id,
                        &tool_name,
                        is_error,
                        if is_error {
                            format!("Tool `{tool_name}` returned an error.")
                        } else {
                            format!("Tool `{tool_name}` completed.")
                        },
                    )
                    .await;
                if let Some(ws_event_tx) = ws_event_tx.as_ref() {
                    let _ = ws_event_tx
                        .send(WsStreamEvent::ToolEnd {
                            run_id: run_id.clone(),
                            conversation_id: conversation_id.clone(),
                            tool_call_id,
                            tool_name,
                            result,
                            is_error,
                        })
                        .await;
                }
            }
        }
    }
}
