use std::sync::Arc;

use tokio::sync::mpsc;
use uuid::Uuid;

use rushdino_common::{
    models::DESKTOP_CONVERSATION_ID,
    timing::{self, Stage},
    Result,
};
use rushdino_providers::{types::ChatResponse, Provider};

use super::{forward_runtime_events, history_ids, PreparedTurn, RecoveryMetadata};
use crate::{
    caller::Turn,
    conversation_completion::{TranscriptPolicy, TurnCompletion},
    engine::{persist_usage_metric_from_execution, AgentConfig, AgentEngine},
    react_loop::run_react_loop,
    runtime_context::{with_tool_execution_context, ToolExecutionContext},
};

impl AgentEngine {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn execute_assistant_with_runtime(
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
