//! Executes a coalesced persistent-bot Heartbeat wake turn using the bot's normal tools
//! and the concise `heartbeat.md` prompt. Silent (`HEARTBEAT_OK`) by default; any operator-facing
//! note passes through `AttentionGuard`.

use std::sync::Arc;

use chrono::Utc;
use rushdino_common::{
    models::{Message, Role},
    AppError, Result,
};
use uuid::Uuid;

use super::InboxDispatcher;
use crate::{
    agent_message_store::AgentMessage,
    engine::{
        bootstrap::{Audience, TurnContext, TurnEnvelope},
        turn_pipeline::{assemble_turn_messages, run_and_complete_turn, TurnExecutionInput},
        AgentConfig,
    },
    heartbeat::{record_wake_outcome, HeartbeatSettingsStore, MIN_ACTED_COOLDOWN_SECS},
    runtime_context::ToolExecutionContext,
    safety::{
        deliver_proactive_in, destination_target_in, evaluate_proactive_in, DeliveryDecision,
    },
    tracing::{Attribution, ModelIdentity, Purpose, SpanKind, SpanStart},
    usage_metrics_store::UsageMetricsStore,
};

const HEARTBEAT_PROMPT: &str = include_str!("../../../../catalog/prompts/jobs/heartbeat.md");
const HEARTBEAT_OK: &str = "HEARTBEAT_OK";
const HEARTBEAT_MAX_ITERATIONS: usize = 12;

fn is_silent_reply(content: &str) -> bool {
    let trimmed = content.trim();
    trimmed.is_empty() || trimmed == HEARTBEAT_OK
}

impl InboxDispatcher {
    pub(super) async fn process_heartbeat_wake(&self, message: &AgentMessage) -> Result<()> {
        let pool = self.turn.conversation.pool();
        let bot_id = message.to_agent.clone();
        let now = Utc::now();

        let settings = HeartbeatSettingsStore::new(pool.as_ref().clone())
            .get()
            .await?;
        if !settings.enabled {
            self.store.mark_processed(&message.id).await?;
            return Ok(());
        }

        self.safety.check_spend_budget().await?;

        let Some(template) = self.turn.agent_manager.get_by_id(&bot_id) else {
            self.store.mark_processed(&message.id).await?;
            return Ok(());
        };
        let Some(engine) = self.upgrade_engine() else {
            self.store.requeue(&message.id).await?;
            return Ok(());
        };
        let Some(tool_registry) = self.turn.registry.upgrade() else {
            self.store.requeue(&message.id).await?;
            return Ok(());
        };
        let Some(session_ctx) = self.turn.session_ctx.upgrade() else {
            self.store.requeue(&message.id).await?;
            return Ok(());
        };
        let choice = engine.background.available_for_bot(&template).await?;
        let provider = choice.provider.clone();
        let active_model = choice.model.clone();
        let metrics_identity: ModelIdentity = choice.trace_identity();
        let provider_label = metrics_identity.provider.clone();

        let conv_id = format!("heartbeat:{bot_id}");
        self.turn
            .conversation
            .create_agent_conversation_with_id(&conv_id, &format!("{}: heartbeat", template.slug))
            .await?;

        let mut preloaded = Vec::new();
        if message.content.contains("task") {
            preloaded.push("team_tasks");
        }
        if message.content.contains("auto-paused bot") {
            preloaded.push("manage_bots");
        }
        if message.content.contains("failed routine") {
            preloaded.push("routines");
        }
        if message.content.contains("failed inbox message") {
            preloaded.push("message_bot");
        }
        let scoped_ctx = Arc::new(session_ctx.workspace().with_at_hand(&preloaded));
        let agent_workspace = self.home_dir.join("agents").join(&bot_id).join("workspace");
        std::fs::create_dir_all(&agent_workspace)
            .map_err(|e| AppError::Agent(format!("failed to create agent workspace: {e}")))?;
        let space_binding = crate::space_binding::SpaceBinding::None;

        let prev_fingerprint: Option<String> = sqlx::query_scalar(
            "SELECT last_fingerprint FROM bot_heartbeat_state WHERE bot_id = ?1",
        )
        .bind(&bot_id)
        .fetch_optional(pool.as_ref())
        .await?
        .flatten();
        let user_prompt = match message.content.find("Pending items:") {
            Some(idx) => format!(
                "{}\n\n{}",
                HEARTBEAT_PROMPT.trim_end(),
                &message.content[idx..]
            ),
            None => HEARTBEAT_PROMPT.to_owned(),
        };

        let effective_run_id = format!("heartbeat:{}", message.id);
        let (tracked_run_id, cancellation_token) = if let Some(runtime) = self.runtime.as_ref() {
            let run_id = Uuid::new_v4().to_string();
            let trace_id = Uuid::new_v4().to_string();
            let registered = runtime
                .insert_traced_assistant_run(
                    &run_id,
                    crate::runtime::AssistantRunParams {
                        session_id: &conv_id,
                        conversation_id: &conv_id,
                        title: &format!("{}: heartbeat", template.slug),
                        input_text: &user_prompt,
                        provider: &provider_label,
                        model: &active_model,
                        fallback_profile_id: template.profile_id.as_deref(),
                        origin: crate::runtime::RunOriginMetadata {
                            source: Some(format!("heartbeat:{bot_id}")),
                        },
                        parent_session_id: None,
                        parent_run_id: None,
                        selected_skills: &[],
                    },
                    trace_id,
                )
                .await
                .is_ok();
            if registered {
                let _ = runtime
                    .mark_running(&run_id, "Heartbeat wake entered active execution.")
                    .await;
                let token = runtime.cancellation_token(&run_id).await;
                (Some(run_id), Some(token))
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };

        let mut prior_history = Vec::new();
        let system_msg = TurnContext {
            bot: &template,
            tools: &scoped_ctx,
            scope: TurnEnvelope {
                event: &effective_run_id,
                policy_key: &effective_run_id,
                chat: &conv_id,
                mission: None,
                space: &space_binding,
                receipt: None,
                trigger_text: Some(&user_prompt),
                trigger_node_id: Some(&conv_id),
                audience: Audience::Team,
            },
            source: Some("heartbeat"),
            selected: &[],
        }
        .prepare(
            pool.as_ref(),
            crate::pinned_instructions::PinnedInstructions::new(
                pool.clone(),
                self.turn.config.pinned_instructions_max_chars,
            ),
            &mut prior_history,
        )
        .await?;

        let user_msg_id = format!("hb:{}", message.id);
        let user_msg = Message::new(user_msg_id.clone(), Role::User, user_prompt.clone());
        self.turn
            .conversation
            .save_message_idempotent(&conv_id, &user_msg)
            .await?;
        let (messages, opening) = assemble_turn_messages(system_msg, prior_history, user_msg);

        let span_name = format!("heartbeat: {}", template.slug);
        let trace = self
            .turn
            .spans
            .with_identity(metrics_identity.clone())
            .root(SpanStart {
                input_excerpt: Some(&user_prompt),
                attributes: Some(serde_json::json!({
                    "messageId": message.id,
                    "purpose": "heartbeat",
                })),
                attribution: Attribution {
                    conversation_id: Some(conv_id.clone()),
                    agent_id: Some(bot_id.clone()),
                    ..Default::default()
                },
                ..SpanStart::new(SpanKind::Request, &span_name)
            });

        let tool_ctx = ToolExecutionContext {
            actor_id: bot_id.clone(),
            session_id: Some(conv_id.clone()),
            conversation_id: Some(conv_id.clone()),
            run_id: tracked_run_id
                .clone()
                .or_else(|| Some(effective_run_id.clone())),
            delegation_depth: 0,
            turn: crate::caller::TurnAuthority::Agent,
            workspace_override: Some(agent_workspace),
            space_binding,
            turn_provider: Some(provider.clone()),
            turn_model: Some(active_model.clone()),
            run_pool: self.runtime.as_ref().map(|r| r.database_pool()),
            cancellation_token,
            ..Default::default()
        };

        let child_config = AgentConfig {
            max_iterations: HEARTBEAT_MAX_ITERATIONS.min(self.turn.config.max_iterations.max(1)),
            model_override: Some(active_model.clone()),
            ..self.turn.config.clone()
        };
        let mut usage_metrics = UsageMetricsStore::new(pool.clone());
        if let Some(runtime) = self.runtime.as_ref() {
            usage_metrics = usage_metrics.with_commit_notifier(runtime.commit_notifier());
        }

        let result = tokio::time::timeout(
            std::time::Duration::from_secs(120),
            run_and_complete_turn(TurnExecutionInput {
                provider,
                tool_registry,
                session_ctx: scoped_ctx,
                tool_context: &tool_ctx,
                messages,
                config: &child_config,
                event_tx: None,
                forwarder: None,
                effective_run_id: tracked_run_id
                    .as_deref()
                    .unwrap_or(effective_run_id.as_str()),
                tracked_run_id: tracked_run_id.as_deref(),
                publish_run_output: false,
                conversation: &self.turn.conversation,
                conversation_id: &conv_id,
                opening_ids: &opening,
                usage_metrics: &usage_metrics,
                metrics_identity: &metrics_identity,
                tracer: Some(trace.store.as_ref()),
                trace: &trace,
                trace_purpose: Some(Purpose::Heartbeat),
                user_msg_id_to_link: Some(&user_msg_id),
                attachment_hydrator: None,
            }),
        )
        .await
        .unwrap_or_else(|_| Err(AppError::Provider("heartbeat wake timed out".into())));

        let response = match result {
            Ok(resp) => {
                if let (Some(runtime), Some(rid)) =
                    (self.runtime.as_ref(), tracked_run_id.as_deref())
                {
                    let _ = runtime.mark_completed(rid, &resp.content).await;
                }
                resp
            }
            Err(err) => {
                if let (Some(runtime), Some(rid)) =
                    (self.runtime.as_ref(), tracked_run_id.as_deref())
                {
                    let _ = runtime.mark_failed(rid, &err.to_string()).await;
                }
                let _ = record_wake_outcome(
                    pool.as_ref(),
                    &bot_id,
                    false,
                    now,
                    MIN_ACTED_COOLDOWN_SECS,
                )
                .await;
                return Err(err);
            }
        };

        let silent = is_silent_reply(&response.content);
        let after_snapshot = crate::heartbeat::backlog_snapshot(
            pool.as_ref(),
            &bot_id,
            template.is_main,
            Utc::now(),
        )
        .await
        .ok()
        .flatten();
        let backlog_changed =
            after_snapshot.as_ref().map(|s| s.fingerprint.as_str()) != prev_fingerprint.as_deref();
        let acted = !silent || backlog_changed;
        record_wake_outcome(pool.as_ref(), &bot_id, acted, now, MIN_ACTED_COOLDOWN_SECS).await?;

        if !silent {
            let destination = if template.is_main {
                "desktop".to_owned()
            } else {
                crate::operator_chat::home_id(&bot_id)
            };
            let policy = self.safety.notifications();
            let notice_body = response.content.trim().to_owned();
            let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
            if let Some(target) =
                destination_target_in(&mut tx, &destination, Some(&bot_id)).await?
            {
                let decision = evaluate_proactive_in(
                    &mut tx,
                    &policy,
                    &destination,
                    "heartbeat",
                    &bot_id,
                    &bot_id,
                    &notice_body,
                    now,
                )
                .await?;
                if matches!(decision, DeliveryDecision::DeliverNow { .. }) {
                    let msg_id = format!("hb-notice:{}", message.id);
                    deliver_proactive_in(
                        &mut tx,
                        &self.turn.conversation,
                        &target,
                        &destination,
                        &bot_id,
                        &msg_id,
                        &notice_body,
                        None,
                        now,
                        false,
                    )
                    .await?;
                }
            }
            tx.commit().await?;
        }

        self.store.mark_processed(&message.id).await
    }
}
