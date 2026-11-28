use std::collections::HashMap;
use std::sync::Arc;

use tokio::sync::mpsc;
use uuid::Uuid;

use rushdino_common::{
    models::DESKTOP_CONVERSATION_ID,
    timing::{self, Stage},
    Result,
};
use rushdino_providers::{types::ChatResponse, Provider};

use super::{
    forward_runtime_events, history_ids, AdmissionOrigin, PendingMainRecovery, PreparedTurn,
    RecoveryMetadata,
};
use crate::{
    caller::{self, Caller, Turn},
    conversation_completion::{TranscriptPolicy, TurnCompletion},
    engine::{
        persist_usage_metric_from_execution, AgentConfig, AgentEngine, AssistantRunJob,
        AssistantRunOutput, AssistantRunOverrides,
    },
    react_loop::run_react_loop,
    runtime_context::{with_tool_execution_context, ToolExecutionContext},
};

impl AgentEngine {
    async fn fail_saved_approval(
        &self,
        root: &str,
        checkpoint: &serde_json::Value,
        reason: &str,
    ) -> Result<()> {
        let mut frames = vec![checkpoint];
        let mut ids = std::collections::HashSet::from([root]);
        while let Some(frame) = frames.pop() {
            if let Some(id) = frame["metadata"]["child_run_id"].as_str() {
                ids.insert(id);
            }
            if let Some(children) = frame["react"]["children"].as_object() {
                frames.extend(children.values());
            }
        }
        for id in ids {
            if let Ok(run) = self.runtime.get_run(id).await {
                if !matches!(
                    run.state,
                    crate::runtime::RunState::Completed
                        | crate::runtime::RunState::Failed
                        | crate::runtime::RunState::Aborted
                ) {
                    self.runtime.mark_failed(id, reason).await?;
                }
            }
        }
        Ok(())
    }

    pub async fn recover_shell_approvals(
        self: &Arc<Self>,
        mut providers: HashMap<String, std::result::Result<Arc<Provider>, String>>,
    ) -> Result<()> {
        let store = crate::approval_checkpoint::ApprovalCheckpointStore::new(self.pool.clone());
        for (run_id, mut checkpoint, _) in store.resumable().await? {
            if let Ok(approvals) = store.open_approvals(&run_id).await {
                crate::approval_checkpoint::stamp_approvals(&mut checkpoint, &approvals);
            }
            let recovered = serde_json::from_value::<RecoveryMetadata>(
                checkpoint.get("engine").cloned().unwrap_or_default(),
            );
            let metadata = match recovered {
                Ok(metadata) => metadata,
                Err(error) => {
                    self.fail_saved_approval(
                        &run_id,
                        &checkpoint,
                        &format!("Invalid saved approval context: {error}"),
                    )
                    .await?;
                    continue;
                }
            };
            let provider_override = match providers.remove(&run_id) {
                Some(Ok(provider)) if provider.model() == metadata.model => Some(provider),
                None if metadata.provider_name == self.provider_name
                    && metadata.model == self.provider.model() =>
                {
                    None
                }
                failure => {
                    let reason = match failure {
                        Some(Err(error)) => error,
                        _ => "original provider and model are unavailable".into(),
                    };
                    self.fail_saved_approval(
                        &run_id,
                        &checkpoint,
                        &format!("Approval recovery: {reason}"),
                    )
                    .await?;
                    continue;
                }
            };
            let job = AssistantRunJob {
                run_id: run_id.clone(),
                session_id: metadata.session_id,
                conversation_id: metadata.conversation_id,
                user_input: metadata.user_input,
                provider_override,
                provider_name: metadata.provider_name,
                model: metadata.model,
                thinking_level_override: metadata.thinking_level,
                permission_policy: crate::caller::PermissionPolicy::Standard,
                permission_task: metadata.permission_task,
                permission_verified: metadata.permission_verified,
                mission_id: metadata.mission_id,
                oversight: None,
                recovery_attempt: 0,
                completion_tx: None,
            };
            if let Err(error) = self.admit_held_run(job).await {
                tracing::error!(%run_id, %error, "failed to recover approval run");
                self.fail_saved_approval(&run_id, &checkpoint, &error.to_string())
                    .await?;
            }
        }
        Ok(())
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
            let persist_user_message = job.recovery_attempt == 0;
            let (next, pending_recovery) = timing::scope(&run_id, "execution", async {
                let execute = Stage::new("execute", "total");
                let mut pending_recovery: Option<PendingMainRecovery> = None;
                let result = Box::pin(self.execute_assistant_with_runtime(
                    &run_id,
                    &session_id,
                    &conversation_id,
                    &user_input,
                    provider_override.clone(),
                    &job.provider_name,
                    &model,
                    thinking_level_override.clone(),
                    job.permission_policy,
                    job.permission_task.clone(),
                    job.permission_verified,
                    job.mission_id.clone(),
                    job.oversight,
                    true,
                    persist_user_message,
                ))
                .await;
                execute.finish();
                let finalize = Stage::new("finalize", "total");
                let completion_tx = job.completion_tx.take();

                match result {
                    Ok(response) => {
                        match self
                            .runtime
                            .mark_completed(&run_id, &response.content)
                            .await
                        {
                            // A failed finalization (a reset may have deleted the
                            // run) still releases the lane below.
                            Err(err) => {
                                tracing::error!(run_id = %run_id, error = %err, "failed to finalize completed run");
                                if let Some(tx) = completion_tx {
                                    let _ = tx.send(Err(err.to_string()));
                                }
                            }
                            Ok(snapshot) => {
                                let _ = crate::approval_checkpoint::ApprovalCheckpointStore::new(
                                    self.pool.clone(),
                                )
                                .delete_chain(&run_id)
                                .await;
                                if let Some(tx) = completion_tx {
                                    let _ = tx.send(
                                        if snapshot.state == crate::runtime::RunState::Completed {
                                            Ok(AssistantRunOutput { response })
                                        } else {
                                            Err(snapshot
                                                .policy
                                                .reason
                                                .clone()
                                                .unwrap_or_else(|| "run aborted".to_owned()))
                                        },
                                    );
                                }
                            }
                        }
                    }
                    Err(err) => match self.runtime.mark_failed(&run_id, &err.to_string()).await {
                        Err(persist_err) => {
                            tracing::error!(
                                run_id = %run_id,
                                error = %persist_err,
                                "failed to persist failed run state"
                            );
                            if let Some(tx) = completion_tx {
                                let _ = tx.send(Err(err.to_string()));
                            }
                        }
                        Ok(snapshot) => {
                            let _ = crate::approval_checkpoint::ApprovalCheckpointStore::new(
                                self.pool.clone(),
                            )
                            .delete_chain(&run_id)
                            .await;
                            let aborted = snapshot.state == crate::runtime::RunState::Aborted
                                || snapshot.abort_requested;
                            let conv_source: Option<String> =
                                sqlx::query_scalar("SELECT source FROM conversations WHERE id = ?")
                                    .bind(&conversation_id)
                                    .fetch_optional(self.pool.as_ref())
                                    .await
                                    .ok()
                                    .flatten();
                            let is_background = snapshot.source.as_deref() == Some("ui_action");
                            match crate::run_recovery::classify_main_failure(
                                &err,
                                aborted,
                                job.recovery_attempt,
                                self.config.auto_recovery,
                                conv_source.as_deref().unwrap_or(""),
                                is_background,
                            ) {
                                crate::run_recovery::RecoveryDecision::WakeMain { kind, summary } => {
                                    pending_recovery = Some(PendingMainRecovery {
                                        kind,
                                        summary,
                                        failed_run_id: run_id.clone(),
                                        session_id: session_id.clone(),
                                        conversation_id: conversation_id.clone(),
                                        original_user_input: user_input.clone(),
                                        provider_override: provider_override.clone(),
                                        provider_name: job.provider_name.clone(),
                                        model: model.clone(),
                                        thinking_level_override: thinking_level_override.clone(),
                                        permission_policy: job.permission_policy,
                                        permission_task: job.permission_task.clone(),
                                        mission_id: job.mission_id.clone(),
                                        oversight: job.oversight,
                                        next_attempt: job.recovery_attempt.saturating_add(1),
                                    });
                                }
                                crate::run_recovery::RecoveryDecision::Skip => {
                                    if job.recovery_attempt > 0
                                        && !aborted
                                        && !is_background
                                        && matches!(
                                            conv_source.as_deref(),
                                            Some("desktop" | "session")
                                        )
                                    {
                                        let notice = crate::run_recovery::fallback_recovery_notice(
                                            &crate::run_recovery::humanize_error_summary(&err),
                                        );
                                        self.publish_recovery_notice(&conversation_id, &run_id, &notice)
                                            .await;
                                    }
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
                    },
                }

                finalize.finish();
                let next = timing::measure("lane_release", "total", self.runtime.finish_assistant_run(&run_id)).await;
                (next, pending_recovery)
            }).await;
            match next {
                Ok(None) => {
                    if let Some(recovery) = pending_recovery {
                        let engine = self.clone();
                        tokio::spawn(async move {
                            if recovery.kind == crate::run_recovery::RecoveryKind::TransientProvider
                            {
                                tokio::time::sleep(crate::run_recovery::transient_retry_delay())
                                    .await;
                            }
                            engine.wake_main_for_recovery(recovery).await;
                        });
                    }
                    return;
                }
                Ok(Some(next_run_id)) => match self
                    .pending_assistant_runs
                    .next_job(&self.runtime, Some(next_run_id))
                    .await
                {
                    Some(next_job) => job = next_job,
                    None => return,
                },
                Err(err) => {
                    tracing::error!(run_id = %run_id, error = %err, "failed to advance session lane");
                    return;
                }
            }
        }
    }

    async fn publish_recovery_notice(&self, conversation_id: &str, run_id: &str, text: &str) {
        let id = format!("recovery:{run_id}:{}", Uuid::new_v4());
        if let Err(error) = sqlx::query(
            "INSERT INTO user_notifications(id,conversation_id,run_id,kind,text,created_at) \
             SELECT ?,?,?,'progress',?,? WHERE EXISTS(SELECT 1 FROM conversations WHERE id=?)",
        )
        .bind(&id)
        .bind(conversation_id)
        .bind(run_id)
        .bind(text)
        .bind(chrono::Utc::now().to_rfc3339())
        .bind(conversation_id)
        .execute(self.pool.as_ref())
        .await
        {
            tracing::warn!(
                run_id = %run_id,
                conversation_id = %conversation_id,
                %error,
                "failed to publish fallback recovery notice"
            );
        }
    }

    fn wake_main_for_recovery(
        self: &Arc<Self>,
        recovery: PendingMainRecovery,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'static>> {
        let engine = self.clone();
        Box::pin(async move {
            let recovery_caller = Caller {
                actor: "recovery".to_owned(),
                turn: Turn::Agent,
                permission_policy: recovery.permission_policy,
                permission_task: recovery.permission_task.clone(),
                permission_verified: false,
                mission_id: recovery.mission_id.clone(),
                oversight: recovery.oversight,
                ..Default::default()
            };
            let prompt = crate::run_recovery::build_main_recovery_prompt(
                recovery.kind,
                &recovery.failed_run_id,
                &recovery.original_user_input,
                &recovery.summary,
            );
            let input = caller::turn_input(Some(&recovery_caller), &prompt);
            let overrides = AssistantRunOverrides {
                permission_policy: recovery.permission_policy,
                permission_task: recovery.permission_task.clone(),
                oversight: recovery.oversight,
                provider: recovery.provider_override.clone(),
                provider_name: Some(recovery.provider_name.clone()),
                model: Some(recovery.model.clone()),
                thinking_level: recovery.thinking_level_override.clone(),
                recovery_attempt: recovery.next_attempt,
                ..Default::default()
            };
            if let Err(error) = engine
                .admit_assistant_run(
                    &recovery.session_id,
                    &recovery.conversation_id,
                    &input,
                    AdmissionOrigin::Untrusted,
                    overrides,
                    Some((false, recovery.mission_id.clone())),
                )
                .await
            {
                tracing::warn!(
                    failed_run_id = %recovery.failed_run_id,
                    conversation_id = %recovery.conversation_id,
                    %error,
                    "failed to admit recovery run"
                );
                let notice = crate::run_recovery::fallback_recovery_notice(&recovery.summary);
                engine
                    .publish_recovery_notice(
                        &recovery.conversation_id,
                        &recovery.failed_run_id,
                        &notice,
                    )
                    .await;
            }
        })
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
        permission_policy: crate::caller::PermissionPolicy,
        permission_task: Option<String>,
        permission_verified: bool,
        mission_id: Option<String>,
        oversight_override: Option<crate::agent_manager::OversightLevel>,
        recoverable: bool,
        persist_user_message: bool,
    ) -> Result<ChatResponse> {
        let setup = Stage::new("prepare", "setup");
        let provider = provider_override.unwrap_or_else(|| self.provider.clone());
        let identity = crate::tracing::ModelIdentity {
            provider: provider_name.to_owned(),
            model: model.to_owned(),
            auth_method: match provider.kind_and_auth().1 {
                rushdino_common::config::AuthMethod::ApiKey => "apikey",
                rushdino_common::config::AuthMethod::OAuth => "oauth",
            }
            .to_owned(),
        };
        let turn_trace_id = self
            .runtime
            .get_run(run_id)
            .await
            .ok()
            .and_then(|snapshot| snapshot.trace_id)
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        timing::bind_trace(&turn_trace_id);
        let trace = crate::tracing::TraceContext::new(
            self.tracer.clone(),
            turn_trace_id,
            Some(conversation_id.to_owned()),
            identity.provider.clone(),
            identity.model.clone(),
            identity.auth_method.clone(),
            Some(user_input),
        );
        let store = crate::approval_checkpoint::ApprovalCheckpointStore::new(self.pool.clone());
        let recovered_chain = store.chain_for_run(run_id).await?;
        let open = store.open_approvals(run_id).await?;
        let recovered_checkpoint = if let Some(mut chain) = recovered_chain {
            crate::approval_checkpoint::stamp_approvals(&mut chain, &open);
            Some(chain)
        } else {
            store
                .for_run(run_id)
                .await?
                .map(|(checkpoint, _)| checkpoint)
        };
        setup.finish();
        let prepare = Stage::new("prepare", "context");
        let (prepared, recovered_verified, recovered_mission) =
            if let Some(checkpoint) = &recovered_checkpoint {
                let metadata: RecoveryMetadata =
                    serde_json::from_value(checkpoint.get("engine").cloned().unwrap_or_default())
                        .map_err(|error| {
                        rushdino_common::AppError::Agent(format!(
                            "invalid approval recovery: {error}"
                        ))
                    })?;
                (
                    Ok(PreparedTurn {
                        messages: metadata.messages,
                        user_msg_id: metadata.user_msg_id,
                        background: None,
                        turn: metadata.turn,
                    }),
                    metadata.permission_verified,
                    metadata.mission_id,
                )
            } else {
                let prepared = crate::tracing::scope::within(Some(&trace), async {
                    let selected_skills = self.runtime.get_selected_skills(run_id).await?;
                    self.prepare_assistant_turn(
                        run_id,
                        conversation_id,
                        user_input,
                        provider_name,
                        model,
                        &selected_skills,
                        persist_user_message,
                        mission_id.as_deref(),
                    )
                    .await
                })
                .await;
                (prepared, permission_verified, mission_id)
            };
        let permission_verified = recovered_verified;
        let mission_id = recovered_mission;
        prepare.finish();
        let PreparedTurn {
            messages,
            user_msg_id,
            background,
            turn,
        } = match prepared {
            Ok(prepared) => prepared,
            Err(err) => {
                trace.finish_error(Some(&err.to_string()));
                return Err(err);
            }
        };
        let checkpoint = if let Some(mut checkpoint) = recovered_checkpoint {
            checkpoint["run_id"] = serde_json::json!(run_id);
            if open.len() == 1 && open[0].call_path.is_empty() {
                checkpoint["resume_request"] = serde_json::to_value(&open[0].request)
                    .map_err(|error| rushdino_common::AppError::Agent(error.to_string()))?;
            }
            Some(checkpoint)
        } else if recoverable
            && turn == Turn::Main
            && background.is_none()
            && permission_policy != crate::caller::PermissionPolicy::FullAccess
        {
            let metadata = RecoveryMetadata {
                messages: messages.clone(),
                user_msg_id: user_msg_id.clone(),
                turn,
                session_id: session_id.to_owned(),
                conversation_id: conversation_id.to_owned(),
                user_input: user_input.to_owned(),
                provider_name: provider_name.to_owned(),
                model: model.to_owned(),
                thinking_level: thinking_level_override.clone(),
                permission_task: permission_task.clone(),
                permission_verified,
                mission_id: mission_id.clone(),
            };
            Some(serde_json::json!({"engine": metadata, "run_id": run_id}))
        } else {
            None
        };
        let opening_ids = history_ids(&messages);
        // A turn on a Build Session's mission works in, and writes only to, the project folder.
        let project_folder =
            match crate::mission_folders::folder_for(self.pool.as_ref(), mission_id.as_deref())
                .await
            {
                Ok(folder) => folder,
                Err(err) => {
                    trace.finish_error(Some(&err.to_string()));
                    return Err(err);
                }
            };

        let pinned_to_project = project_folder.is_some();

        let (internal_tx, internal_rx) = mpsc::channel(128);
        let runtime = self.runtime.clone();
        let run_id = run_id.to_owned();
        let conversation_id = conversation_id.to_owned();
        let run_id_for_events = run_id.clone();
        let forwarder = tokio::spawn(async move {
            forward_runtime_events(runtime, run_id_for_events, internal_rx).await;
        });

        let tool_context = ToolExecutionContext {
            actor_id: "main".to_owned(),
            session_id: Some(session_id.to_owned()),
            conversation_id: Some(conversation_id.to_owned()),
            run_id: Some(run_id.clone()),
            delegation_depth: 0,
            turn,
            permission_policy,
            permission_task,
            workspace_fenced: project_folder.is_some(),
            workspace_override: project_folder,
            root_run_id: None,
            root_chat: None,
            parent_context: None,
            mission_id: mission_id.or_else(|| Some(run_id.clone())),
            hop_count: 0,
            permission_verified,
            oversight: crate::agent_manager::OversightLevel::effective(
                self.agent_manager.get_main().oversight,
                oversight_override,
            ),
        };

        let effective_config = AgentConfig {
            max_iterations: crate::mission_folders::iteration_limit(
                pinned_to_project,
                self.config.max_iterations,
            ),
            model_override: Some(model.to_owned()),
            thinking_level: thinking_level_override
                .unwrap_or_else(|| self.effective_thinking_level()),
            ..self.config.clone()
        };
        let (tool_registry, session_ctx) = if let Some(kind) = background {
            (
                self.tool_registry.clone(),
                Arc::new(self.background_tooling(kind)),
            )
        } else if conversation_id == DESKTOP_CONVERSATION_ID {
            (
                self.tool_registry.clone(),
                Arc::new(self.session_ctx.for_main_chat()),
            )
        } else {
            (self.tool_registry.clone(), self.main_tooling())
        };
        let model_call = crate::model_choice::with_provider(Some(provider.clone()), async {
            with_tool_execution_context(
                tool_context,
                Box::pin(run_react_loop(
                    provider,
                    tool_registry,
                    session_ctx,
                    messages,
                    &effective_config,
                    Some(internal_tx),
                    Some(run_id.as_str()),
                    Some(&trace),
                )),
            )
            .await
        });
        let model_call = async {
            let pooled = crate::approval_checkpoint::bind_pool(self.pool.clone(), async {
                crate::approval_checkpoint::flush().await?;
                model_call.await
            });
            if let Some(checkpoint) = checkpoint {
                crate::approval_checkpoint::scope(checkpoint, pooled).await
            } else {
                crate::managed_commands::scope(&run_id, self.pool.clone(), pooled).await
            }
        };
        let result = timing::measure("model_loop", "total", model_call).await;

        if let Err(error) = &result {
            trace.finish_error(Some(&error.to_string()));
        }
        if persist_user_message {
            self.tracer
                .link_message(&trace.trace_id, &user_msg_id, &conversation_id)
                .await;
        }
        let (response, all_messages, _timing) = result?;
        let _ = timing::measure("events", "drain", forwarder).await;
        let completion = Stage::new("completion", "total");
        let stored = self
            .conversation
            .complete_turn(
                &conversation_id,
                TurnCompletion {
                    notification_run: Some(&run_id),
                    run_output: Some(&response.content),
                    opening_ids: &opening_ids,
                    messages: &all_messages,
                    transcript: TranscriptPolicy::Preserve,
                },
            )
            .await;
        let stored = match stored {
            Ok(stored) => stored,
            Err(error) => {
                trace.finish_error(Some(&error.to_string()));
                return Err(error);
            }
        };
        for message in &stored {
            self.tracer
                .link_message(&trace.trace_id, &message.id, &conversation_id)
                .await;
        }
        persist_usage_metric_from_execution(
            &self.usage_metrics,
            &conversation_id,
            &response,
            &identity,
        )
        .await;
        completion.finish();
        trace.finish_ok(Some(&response.content));
        Ok(response)
    }
}
