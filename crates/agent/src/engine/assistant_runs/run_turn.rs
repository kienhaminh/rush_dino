use std::sync::Arc;

use tokio::sync::mpsc;
use uuid::Uuid;

use rushdino_common::{
    timing::{self, Stage},
    Result,
};
use rushdino_providers::{types::ChatResponse, Provider};

use super::{forward_runtime_events_with_live_stream, AdmissionOrigin, PreparedTurn};
use crate::{
    engine::{
        turn_pipeline::{run_and_complete_turn, TurnExecutionInput},
        AgentConfig, AgentEngine,
    },
    runtime_context::ToolExecutionContext,
};

impl AgentEngine {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn execute_assistant_with_runtime(
        &self,
        run_id: &str,
        session_id: &str,
        conversation_id: &str,
        user_input: &str,
        origin: AdmissionOrigin,
        provider_override: Option<Arc<Provider>>,
        provider_name: &str,
        model: &str,
        thinking_level_override: Option<rushdino_providers::types::ThinkingLevel>,
        mission_id: Option<String>,
        ephemeral_context: &[rushdino_common::models::Message],
        _recoverable: bool,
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
                rushdino_common::config::AuthMethod::Cli => "cli",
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
        let trace = crate::tracing::TraceContext::root(
            self.tracer.clone(),
            turn_trace_id,
            identity.clone(),
            crate::tracing::SpanStart {
                input_excerpt: Some(user_input),
                attribution: crate::tracing::Attribution {
                    conversation_id: Some(conversation_id.to_owned()),
                    agent_id: Some(self.agent_manager.get_main().id),
                    ..Default::default()
                },
                ..crate::tracing::SpanStart::new(crate::tracing::SpanKind::Request, "request")
            },
        );
        setup.finish();
        let prepare = Stage::new("prepare", "context");
        let prepared = crate::tracing::scope::within(Some(&trace), async {
            let selected_skills = self.runtime.get_selected_skills(run_id).await?;
            let prepared = self
                .prepare_assistant_turn(
                    run_id,
                    conversation_id,
                    user_input,
                    origin,
                    provider_name,
                    model,
                    &selected_skills,
                    ephemeral_context,
                    persist_user_message,
                    mission_id.as_deref(),
                )
                .await?;
            Ok::<_, rushdino_common::AppError>((prepared, selected_skills))
        })
        .await;
        prepare.finish();
        let (
            PreparedTurn {
                messages,
                opening_ids,
                user_msg_id,
                session_ctx,
                space_binding,
                turn,
                desktop_turn,
                operator_chat_id,
            },
            selected_skills,
        ) = match prepared {
            Ok(prepared) => prepared,
            Err(err) => {
                trace.finish_error(Some(&err.to_string()));
                return Err(err);
            }
        };

        let (internal_tx, internal_rx) = mpsc::channel(128);
        let runtime = self.runtime.clone();
        let run_id = run_id.to_owned();
        let conversation_id = conversation_id.to_owned();
        let run_id_for_events = run_id.clone();
        let conv_id_for_events = conversation_id.clone();
        let live_stream = self.live_stream_bus();
        let routine = matches!(origin, AdmissionOrigin::Routine(_));
        let forwarder = tokio::spawn(async move {
            if routine {
                let mut internal_rx = internal_rx;
                while internal_rx.recv().await.is_some() {}
                return;
            }
            forward_runtime_events_with_live_stream(
                runtime,
                run_id_for_events,
                Some(conv_id_for_events),
                live_stream,
                internal_rx,
            )
            .await;
        });

        let cancellation_token = self.runtime.cancellation_token(&run_id).await;
        let provisional = matches!(origin, AdmissionOrigin::Routine(true));
        let routine_loop_id = if routine {
            sqlx::query_scalar::<_, Option<String>>("SELECT loop_id FROM agent_messages WHERE id=?")
                .bind(conversation_id.strip_prefix("routine:").unwrap_or_default())
                .fetch_optional(self.pool.as_ref())
                .await?
                .flatten()
        } else {
            None
        };
        let routine_destination = if routine && !provisional {
            sqlx::query_scalar::<_, Option<String>>(
                "SELECT root_chat_conversation_id FROM agent_messages WHERE id=?",
            )
            .bind(conversation_id.strip_prefix("routine:").unwrap_or_default())
            .fetch_optional(self.pool.as_ref())
            .await?
            .flatten()
            .or_else(|| Some(rushdino_common::models::DESKTOP_CONVERSATION_ID.to_owned()))
        } else {
            None
        };
        let source = match &space_binding {
            crate::mission_folders::SpaceBinding::DesktopSpace { .. }
            | crate::mission_folders::SpaceBinding::LegacyPinnedFolder { .. } => {
                sqlx::query_scalar::<_, String>(
                    "SELECT content FROM operator_run_sources WHERE run_id=?",
                )
                .bind(&run_id)
                .fetch_optional(self.pool.as_ref())
                .await?
            }
            crate::mission_folders::SpaceBinding::None => Some(user_input.to_owned()),
        };
        let operator_messages = if origin == AdmissionOrigin::DirectOperator
            && turn == crate::caller::Turn::Main
            && source.is_some()
            && crate::caller::agent_turn(user_input).is_none()
        {
            messages
                .iter()
                .find(|message| message.id == user_msg_id)
                .map(|message| crate::runtime_context::OperatorMessage {
                    id: message.id.clone(),
                    text: source.unwrap_or_default(),
                    conversation_id: conversation_id.clone(),
                    said_at: message.created_at,
                })
                .into_iter()
                .collect()
        } else {
            Vec::new()
        };
        let routine_read_only = routine
            && selected_skills
                .iter()
                .any(|s| self.skill_manager.is_read_only_playbook(&s.name));
        let session_ctx = if routine_read_only {
            Arc::new(
                session_ctx
                    .restricted_to(crate::engine::subagents::READ_ONLY_TOOLS)
                    .inherit_tool_metrics(&session_ctx),
            )
        } else {
            session_ctx
        };
        let mut tool_context = ToolExecutionContext {
            operator_messages: Arc::new(std::sync::RwLock::new(operator_messages)),
            source_reads: crate::source_reads::SourceReads::for_run(&run_id),
            tool_call_id: None,
            action_request: matches!(origin, AdmissionOrigin::DirectOperator)
                .then(|| Arc::from(user_input)),
            generated_channel_images: None,
            actor_id: self.agent_manager.get_main().id,
            actor_is_main: true,
            group_task_receipt: match origin {
                AdmissionOrigin::GroupTask(receipt) => Some(receipt.to_string()),
                _ => None,
            },
            channel_receipt_id: match origin {
                AdmissionOrigin::ChannelMessage(receipt) => Some(receipt.to_string()),
                _ => None,
            },
            telegram_card_dm_id: (origin == AdmissionOrigin::TelegramCardSelection)
                .then(|| conversation_id.to_owned()),
            session_id: Some(session_id.to_owned()),
            conversation_id: Some(conversation_id.to_owned()),
            run_id: Some(run_id.clone()),
            delegation_depth: 0,
            turn,
            workspace_override: space_binding
                .pinned_root()
                .map(std::path::Path::to_path_buf),
            space_binding,
            root_run_id: None,
            root_chat: if provisional {
                Some(crate::runtime_context::RootChat {
                    session_id: Some(conversation_id.clone()),
                    conversation_id: conversation_id.clone(),
                })
            } else {
                routine_destination.map(|id| crate::runtime_context::RootChat {
                    session_id: Some(id.clone()),
                    conversation_id: id,
                })
            },
            desktop_turn,
            operator_chat_id,
            parent_context: None,
            mission_id: mission_id.or_else(|| Some(run_id.clone())),
            hop_count: 0,
            turn_provider: Some(provider.clone()),
            turn_model: Some(model.to_owned()),
            run_pool: Some(self.pool.clone()),
            cancellation_token: Some(cancellation_token),
            pause_operator: (routine && !provisional)
                .then(|| self.operator.clone())
                .flatten(),
            loop_id: routine_loop_id,
            ..Default::default()
        };
        tool_context.channel_group =
            crate::channel_turn::serves_channel_group(&self.pool, &tool_context).await;

        let effective_config = AgentConfig {
            max_iterations: crate::mission_folders::iteration_limit(
                tool_context.space_binding.is_space(),
                self.config.max_iterations,
            ),
            model_override: Some(model.to_owned()),
            thinking_level: thinking_level_override
                .unwrap_or_else(|| self.effective_thinking_level()),
            ..self.config.clone()
        };
        let response = run_and_complete_turn(TurnExecutionInput {
            provider,
            tool_registry: self.tool_registry.clone(),
            session_ctx,
            tool_context: &tool_context,
            messages,
            config: &effective_config,
            event_tx: Some(internal_tx),
            forwarder: Some(forwarder),
            effective_run_id: &run_id,
            tracked_run_id: Some(&run_id),
            publish_run_output: true,
            conversation: &self.conversation,
            conversation_id: &conversation_id,
            opening_ids: &opening_ids,
            usage_metrics: &self.usage_metrics,
            metrics_identity: &identity,
            tracer: Some(&self.tracer),
            trace: &trace,
            trace_purpose: None,
            user_msg_id_to_link: persist_user_message.then_some(user_msg_id.as_str()),
            attachment_hydrator: self.attachment_hydrator.as_ref(),
        })
        .await?;
        if origin == AdmissionOrigin::DirectOperator
            && turn == crate::caller::Turn::Main
            && desktop_turn
            && conversation_id == rushdino_common::models::DESKTOP_CONVERSATION_ID
        {
            if let Err(error) = crate::fresh_bootstrap::record_turn_completed(&self.pool).await {
                tracing::warn!(%error, "could not update fresh-install bootstrap state");
            }
        }
        Ok(response)
    }
}
