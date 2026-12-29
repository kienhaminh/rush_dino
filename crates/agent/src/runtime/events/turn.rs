use std::sync::Arc;

use uuid::Uuid;

use rushdino_common::{
    models::{Message, Role},
    prompt, AppError, Result,
};

use super::BotEvents;
use crate::{
    agent_message_store::{AgentMessage, AgentMessageState, SendMessageOptions},
    background_processes::DelegationProcessGuard,
    engine::{
        assistant_runs::forward_runtime_events_with_live_stream,
        context::{title_from, Audience, TurnContext, TurnEnvelope},
        turn_pipeline::{assemble_turn_messages, prepare_prior_history, TurnExecutionInput},
        AgentConfig,
    },
    runtime_context::{PeerMessage, RootChat, ToolExecutionContext},
    team_inbox::MAX_MISSION_HOPS,
    tracing::{Attribution, ModelIdentity, SpanKind, SpanStart},
    usage_metrics_store::UsageMetricsStore,
};

fn peer_message(message: &AgentMessage) -> PeerMessage {
    if message.reply_to_message_id.is_none()
        && matches!(message.kind.as_str(), "message" | "request" | "handoff")
    {
        PeerMessage::New
    } else {
        PeerMessage::FollowUp
    }
}

// A channel lane restricts the audience even when the sender is a teammate.
// Only the channel's own receipt posts the final answer publicly.
fn peer_turn_input(
    message: &AgentMessage,
    channel: Option<&str>,
    provisional: bool,
    same_thread: bool,
) -> String {
    if message.loop_id.is_some() {
        crate::agent_loops::routine_input(
            &message.content,
            message.root_chat_conversation_id.is_some(),
            provisional,
            same_thread,
        )
    } else if crate::channel_turn::channel_of_sender(&message.from_agent).is_some() {
        crate::channel_turn::channel_turn_input(message.channel_card.as_deref(), &message.content)
    } else {
        let reply_hint = if channel.is_some() {
            if message.reply_to_message_id.is_some() {
                let follow_up = format!(prompt!(inbox.follow_up), message.from_agent);
                format!("{}\n{}", prompt!(channel.relay), follow_up)
            } else {
                prompt!(channel.relay).to_owned()
            }
        } else if message.reply_to_message_id.is_some() {
            format!(prompt!(inbox.follow_up), message.from_agent)
        } else {
            format!(prompt!(inbox.reply), message.from_agent)
        };
        let extra_suffix = if message.artifact_refs.is_empty() {
            String::new()
        } else {
            format!(
                "\n\n## Attached Artifacts\n\n- {}",
                message.artifact_refs.join("\n- ")
            )
        };
        let sources = if message.outside_sources.is_empty() {
            channel
                .map(crate::channel_turn::channel_sender)
                .unwrap_or_default()
        } else {
            message.outside_sources.join(", ")
        };
        let outside_note = if sources.is_empty() {
            String::new()
        } else {
            format!(
                concat!(prompt!(inbox.outside), "\n"),
                message.from_agent, sources
            )
        };
        format!(
            prompt!(inbox.message),
            message.from_agent,
            message.id,
            message.created_at,
            outside_note,
            message.content,
            extra_suffix,
            reply_hint
        )
    }
}

impl BotEvents {
    pub(super) async fn process_message(
        &self,
        agent_name: &str,
        queue_key: &str,
        message: AgentMessage,
    ) -> Result<()> {
        if self.block_unavailable_routine(&message).await? {
            return Ok(());
        }

        self.safety.check_spend_budget().await?;

        let template = self
            .turn
            .agent_manager
            .get_by_id(agent_name)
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

        let scoped_ctx = session_ctx.workspace();

        let heartbeat = message.from_agent == crate::heartbeat::SENDER
            && message.kind == crate::heartbeat::KIND;
        let mut previous = None;
        let (provider, child_config, identity) = if heartbeat {
            let pool = self.turn.conversation.pool();
            if !crate::heartbeat::HeartbeatSettingsStore::new(pool.as_ref().clone())
                .enabled()
                .await?
            {
                return self.store.mark_processed(&message.id).await;
            }
            previous = sqlx::query_scalar::<_, Option<String>>(
                "SELECT last_fingerprint FROM bot_heartbeat_state WHERE bot_id=?",
            )
            .bind(agent_name)
            .fetch_optional(pool.as_ref())
            .await?
            .flatten();
            let engine = self
                .upgrade_engine()
                .ok_or_else(|| AppError::Agent("Bot engine unavailable".into()))?;
            let choice = engine.background.available_for_bot(&template).await?;
            let config = AgentConfig {
                max_iterations: self.turn.config.max_iterations.clamp(1, 12),
                model_override: Some(choice.model.clone()),
                ..self.turn.config.clone()
            };
            (
                choice.provider.clone(),
                config,
                Some(choice.trace_identity()),
            )
        } else {
            self.resolve_teammate_model(&template, &message).await?
        };

        let agent_workspace = self
            .home_dir
            .join("agents")
            .join(agent_name)
            .join("workspace");
        std::fs::create_dir_all(&agent_workspace)
            .map_err(|e| AppError::Agent(format!("failed to create agent workspace: {e}")))?;
        let group_input = if crate::groups::wakes::is_group_sender(&message.from_agent) {
            match crate::groups::wakes::turn_input(self.store.pool().as_ref(), &message.id).await? {
                Some(input) => Some(input),
                None => {
                    crate::groups::wakes::skip(&self.store, &message).await?;
                    return Ok(());
                }
            }
        } else {
            None
        };
        let conv_id = if let Some(input) = &group_input {
            input.conversation_id.clone()
        } else {
            super::dispatch::event_conversation_id(&message, queue_key)
        };
        let channel = crate::channel_turn::channel_of_sender(&message.from_agent)
            .or_else(|| crate::channel_turn::channel_of_conversation(&conv_id))
            .or_else(|| {
                message
                    .root_chat_conversation_id
                    .as_deref()
                    .and_then(crate::channel_turn::channel_of_conversation)
            });
        let from_channel = channel.is_some();
        let outside =
            from_channel || message.from_agent == crate::agent_message_store::TELEGRAM_CARD_SENDER;
        let scoped_ctx = Arc::new(scoped_ctx);

        let provider_label = provider.label().to_owned();
        let active_model = child_config
            .model_override
            .clone()
            .unwrap_or_else(|| provider.model().to_owned());
        let model_key = format!("{provider_label}/{active_model}");
        let user_msg_id = if heartbeat {
            format!("hb:{}", message.id)
        } else {
            format!("inbox-user:{}", message.id)
        };
        let pool = self.turn.conversation.pool();
        let paired_dm = message.from_agent == crate::agent_message_store::TELEGRAM_CARD_SENDER
            && message
                .root_chat_conversation_id
                .as_deref()
                .is_some_and(|id| crate::operator_chat::is_dm(agent_name, id));

        // Run independent pre-TTFT DB lookups & conversation setup concurrently.
        let (space_binding_res, prior_res) = tokio::join!(
            crate::space_binding::SpaceBinding::resolve(
                &pool,
                message.mission_id.as_deref(),
                message
                    .root_chat_conversation_id
                    .as_deref()
                    .or(Some(&conv_id)),
            ),
            async {
                self.turn
                    .conversation
                    .create_agent_conversation_with_id(&conv_id, &format!("{agent_name}: inbox"))
                    .await?;
                if heartbeat {
                    return Ok(Vec::new());
                }
                prepare_prior_history(
                    &self.turn.conversation,
                    &conv_id,
                    &model_key,
                    std::slice::from_ref(&user_msg_id),
                )
                .await
            },
        );
        // A turn on a Space file's mission works in, and writes only to, the Space folder.
        let space_binding = space_binding_res?;
        let agent_workspace = match &space_binding {
            crate::space_binding::SpaceBinding::LegacyPinnedFolder { root, .. } => root.clone(),
            crate::space_binding::SpaceBinding::DesktopSpace { .. }
            | crate::space_binding::SpaceBinding::None => agent_workspace,
        };
        let child_config = AgentConfig {
            max_iterations: crate::space_binding::iteration_limit(
                space_binding.is_space(),
                child_config.max_iterations,
            ),
            ..child_config
        };
        let routine_ctx = if let Some(loop_id) = message.loop_id.as_deref() {
            match crate::agent_loops::prepare_routine_execution(
                pool.as_ref(),
                self.turn.skills.as_ref(),
                loop_id,
            )
            .await
            {
                Ok(ctx) => Some(ctx),
                Err(err) => {
                    let store = crate::agent_loops::AgentLoopStore::new(pool.clone());
                    let _ = store
                        .finish_run_by_message(
                            loop_id,
                            &message.id,
                            "blocked",
                            None,
                            Some(&err.to_string()),
                            chrono::Utc::now(),
                        )
                        .await;
                    self.store.mark_processed(&message.id).await?;
                    return Ok(());
                }
            }
        } else {
            None
        };
        let routine_skills = routine_ctx
            .as_ref()
            .map(|ctx| ctx.selected_skills.clone())
            .unwrap_or_default();
        let read_only = routine_ctx.as_ref().is_some_and(|ctx| ctx.read_only);
        let scoped_ctx = if read_only {
            Arc::new(
                scoped_ctx
                    .restricted_to(crate::tool_contract::READ_ONLY_TOOLS)
                    .inherit_tool_metrics(&scoped_ctx),
            )
        } else {
            scoped_ctx
        };
        let mut prior_history = prior_res?;
        if let Some(ctx) = &routine_ctx {
            prior_history.extend(ctx.ephemeral_messages.iter().cloned());
        }
        if let Some(input) = &group_input {
            prior_history.push(input.ephemeral_context.clone());
        }
        // Channel inbox receipts identify their own public conversation. Never inherit an
        // unrelated root chat for an outside-channel delivery.
        let channel_chat = crate::channel_turn::channel_of_sender(&message.from_agent)
            .map(crate::channel_turn::channel_conversation_id);
        let handoff_chat = if group_input.is_some() {
            conv_id.as_str()
        } else {
            channel_chat
                .as_deref()
                .or(message.root_chat_conversation_id.as_deref())
                .unwrap_or(&conv_id)
        };
        let delivery_key = format!("inbox:{}", message.id);
        let provisional = routine_ctx.as_ref().is_some_and(|ctx| ctx.quiet);
        let same_thread = routine_ctx.as_ref().is_some_and(|ctx| ctx.same_thread);
        let user_content = if heartbeat {
            message.content.clone()
        } else if crate::bot_greeting::is_greeting_sender(&message.from_agent) {
            crate::bot_greeting::turn_input()
        } else if let Some(input) = &group_input {
            input.prompt.clone()
        } else if message.from_agent == crate::agent_message_store::TELEGRAM_CARD_SENDER {
            crate::agent_message_store::telegram_card_input(&message.content)
        } else {
            peer_turn_input(&message, channel, provisional, same_thread)
        };
        let internal_peer_message = (group_input.is_none()
            && !outside
            && message.loop_id.is_none()
            && message.outside_sources.is_empty()
            && self
                .turn
                .agent_manager
                .get_by_id(&message.from_agent)
                .is_some())
        .then(|| peer_message(&message));
        let system_msg = TurnContext {
            bot: &template,
            scope: TurnEnvelope {
                policy_key: &delivery_key,
                chat: handoff_chat,
                mission: message.mission_id.as_deref(),
                space: &space_binding,
                receipt: (message.loop_id.is_none() && channel_chat.is_some())
                    .then_some(message.id.as_str()),
                audience: if outside || !message.outside_sources.is_empty() {
                    Audience::Outside
                } else {
                    // Inbox senders (including legacy "operator" rows) do not
                    // authenticate a private chat. Group membership is checked separately.
                    Audience::Team
                },
            },
            source: if paired_dm {
                Some(rushdino_common::models::TELEGRAM_DM_SOURCE)
            } else if group_input.is_some() {
                Some("group")
            } else {
                None
            },
            selected: &routine_skills,
        }
        .prepare_with_query(
            &pool,
            crate::pinned_instructions::PinnedInstructions::new(
                pool.clone(),
                self.turn.config.pinned_instructions_max_chars,
            ),
            &mut prior_history,
            &user_content,
            self.turn.memory_jev.as_deref(),
            crate::memory::unified::RecallEnvironment::new(&active_model, &scoped_ctx),
        )
        .await?;
        let user_msg = Message::new(user_msg_id.clone(), Role::User, user_content.clone());
        self.turn
            .conversation
            .save_message_idempotent(&conv_id, &user_msg)
            .await?;

        use crate::bot_identity::TurnService;
        let service = if let Some(channel_id) = channel {
            TurnService::Channel(channel_id)
        } else if paired_dm {
            TurnService::TelegramDm
        } else {
            TurnService::Internal
        };
        let service_identity = service.resolve(&pool, agent_name).await?;
        let (messages, opening) = assemble_turn_messages(system_msg, prior_history, user_msg);

        let root_chat = if provisional {
            Some(RootChat {
                session_id: Some(conv_id.clone()),
                conversation_id: conv_id.clone(),
            })
        } else {
            message
                .root_chat_conversation_id
                .as_deref()
                .filter(|id| !id.trim().is_empty())
                .map(|conversation_id| RootChat {
                    session_id: Some(conversation_id.to_owned()),
                    conversation_id: conversation_id.to_owned(),
                })
        };
        let span_name = if heartbeat {
            format!("heartbeat: {}", template.slug)
        } else {
            format!("inbox: {}", template.slug)
        };
        let metrics_identity = identity.clone().unwrap_or_else(|| ModelIdentity {
            provider: provider_label.clone(),
            model: active_model.to_owned(),
            auth_method: match provider.kind_and_auth().1 {
                rushdino_common::config::AuthMethod::ApiKey => "apikey",
                rushdino_common::config::AuthMethod::OAuth => "oauth",
                rushdino_common::config::AuthMethod::Cli => "cli",
            }
            .to_owned(),
        });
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
        crate::bot_identity::bind_turn(&trace, agent_name, &service_identity, &message.id).await;

        let runtime = self
            .runtime
            .as_ref()
            .ok_or_else(|| AppError::Agent("Inbox turns require a runtime".into()))?;
        let run_id = Uuid::new_v4().to_string();
        let params = crate::runtime::AssistantRunParams {
            session_id: &conv_id,
            conversation_id: &conv_id,
            title: &format!("{agent_name}: {}", title_from(&message.content)),
            input_text: &message.content,
            provider: &provider_label,
            model: &active_model,
            fallback_profile_id: template
                .profile_id
                .as_deref()
                .or(message.assignment_profile_id.as_deref()),
            origin: crate::runtime::RunOriginMetadata {
                source: Some(if heartbeat {
                    format!("heartbeat:{agent_name}")
                } else if message.loop_id.is_some() {
                    "routine".to_owned()
                } else {
                    format!("agent:{agent_name}")
                }),
            },
            parent_session_id: message.root_chat_conversation_id.as_deref(),
            parent_run_id: message.root_run_id.as_deref(),
            selected_skills: &routine_skills,
        };
        let mut tx = self.store.pool().begin_with("BEGIN IMMEDIATE").await?;
        if group_input.is_some() {
            crate::groups::wakes::bind_run(&mut tx, &message, &run_id).await?;
        }
        crate::runtime::AgentRuntime::insert_traced_assistant_run_in(
            &mut tx,
            &run_id,
            params,
            trace.trace_id.clone(),
        )
        .await?;
        if message.loop_id.is_none()
            && crate::channel_turn::channel_of_sender(&message.from_agent).is_some()
        {
            sqlx::query("INSERT INTO channel_turn_runs(run_id,inbound_id)
                SELECT ?1,m.id FROM channel_messages m WHERE m.channel_id=?2 AND m.id=COALESCE(
                    (SELECT inbound_id FROM channel_message_turns WHERE agent_message_id=?3 AND bot_id=?4),
                    (SELECT id FROM channel_messages WHERE channel_id=?2 AND direction='in' AND agent_message_id=?3 LIMIT 1),?3)")
                .bind(&run_id).bind(channel).bind(&message.id).bind(agent_name).execute(&mut *tx).await?;
        }
        // Heartbeat delivery applies notification policy and must never recover as a peer reply.
        if !heartbeat
            && group_input.is_none()
            && message.loop_id.is_none()
            && crate::channel_turn::channel_of_sender(&message.from_agent).is_none()
            && message.from_agent != crate::agent_message_store::TELEGRAM_CARD_SENDER
        {
            sqlx::query(
                "INSERT OR REPLACE INTO peer_inbox_runs (message_id, run_id) VALUES (?1, ?2)",
            )
            .bind(&message.id)
            .bind(&run_id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        runtime
            .mark_running(&run_id, "Inbox message entered active execution.")
            .await?;
        let (tx, rx) = tokio::sync::mpsc::channel(64);
        let rt = runtime.clone();
        let rid = run_id.clone();
        let event_conv_id = conv_id.clone();
        let live_stream = self.upgrade_engine().and_then(|e| e.live_stream_bus());
        let handle = tokio::spawn(async move {
            forward_runtime_events_with_live_stream(rt, rid, Some(event_conv_id), live_stream, rx)
                .await;
        });
        let event_tx = (!heartbeat && message.loop_id.is_none()).then_some(tx);
        let forwarder = Some(handle);
        let run_pool = Some(runtime.database_pool());
        let cancellation_token = Some(runtime.cancellation_token(&run_id).await);
        let operator_messages = if group_input.is_some() {
            crate::groups::wakes::operator_words(pool.as_ref(), &conv_id, &run_id, &message.id)
                .await?
        } else {
            Vec::new()
        };
        // A run woken by outside words (an outside chat, an event, a card selection), or by a
        // teammate whose run had read them, carries that on to what it sends.
        let source_reads = crate::source_reads::SourceReads::default();
        for source in &message.outside_sources {
            source_reads.record_outside(source);
        }
        if from_channel || message.from_agent == crate::agent_message_store::TELEGRAM_CARD_SENDER {
            source_reads.record_outside(&message.from_agent);
        }
        let mut child_ctx = ToolExecutionContext {
            read_only,
            operator_messages: Arc::new(std::sync::RwLock::new(operator_messages)),
            source_reads: source_reads.clone(),
            tool_call_id: None,
            actor_id: agent_name.to_owned(),
            actor_is_main: template.is_main,
            generated_channel_images: None,
            internal_peer_message,
            channel_receipt_id: (message.loop_id.is_none()
                && crate::channel_turn::channel_of_sender(&message.from_agent).is_some())
            .then(|| message.id.clone()),
            telegram_card_dm_id: (message.from_agent
                == crate::agent_message_store::TELEGRAM_CARD_SENDER)
                .then(|| {
                    message
                        .root_chat_conversation_id
                        .clone()
                        .unwrap_or_default()
                }),
            session_id: Some(conv_id.clone()),
            conversation_id: Some(conv_id.clone()),
            run_id: Some(run_id.clone()),
            delegation_depth: 0,
            turn: crate::caller::TurnAuthority::Agent,
            workspace_override: Some(agent_workspace),
            space_binding,
            root_run_id: message.root_run_id.clone(),
            root_chat,
            trigger: {
                use crate::runtime_context::RunTrigger;
                if heartbeat {
                    RunTrigger::Heartbeat
                } else if message.loop_id.is_some() {
                    RunTrigger::Routine
                } else if group_input.is_some() {
                    RunTrigger::GroupMessage
                } else if outside {
                    RunTrigger::ChannelMessage
                } else if crate::bot_greeting::is_greeting_sender(&message.from_agent) {
                    RunTrigger::Greeting
                } else if crate::process_wake::is_process_sender(&message.from_agent) {
                    RunTrigger::ProcessCompleted
                } else {
                    RunTrigger::BotMessage
                }
            },
            mission_id: message.mission_id.clone(),
            hop_count: message.hop_count,
            turn_provider: Some(provider.clone()),
            turn_model: Some(active_model.to_owned()),
            memory_tools: std::sync::Arc::downgrade(&scoped_ctx),
            run_pool,
            cancellation_token,
            pause_operator: message
                .loop_id
                .is_some()
                .then(|| self.turn.operator.clone())
                .flatten(),
            loop_id: message.loop_id.clone(),
            context_map_event_key: Some(delivery_key.clone()),
            ..Default::default()
        };
        child_ctx.channel_group = crate::channel_turn::serves_channel_group(
            self.turn.conversation.pool().as_ref(),
            &child_ctx,
        )
        .await;

        let mut process_guard = DelegationProcessGuard::new(self.processes.clone(), run_id.clone());
        let usage_metrics = UsageMetricsStore::new(self.turn.conversation.pool().clone())
            .with_commit_notifier(runtime.commit_notifier());
        let execution = runtime.execute_turn(TurnExecutionInput {
            provider,
            tool_registry: registry,
            session_ctx: scoped_ctx,
            tool_context: &child_ctx,
            messages,
            config: &child_config,
            event_tx,
            forwarder,
            publish_run_output: !heartbeat,
            conversation: &self.turn.conversation,
            conversation_id: &conv_id,
            opening_ids: &opening,
            usage_metrics: &usage_metrics,
            metrics_identity: &metrics_identity,
            // Preserve the exact inbox receipt and reply for later, owner-scoped attribution.
            tracer: (!outside && message.outside_sources.is_empty())
                .then_some(trace.store.as_ref()),
            trace: &trace,
            trace_purpose: Some(if heartbeat {
                crate::tracing::Purpose::Heartbeat
            } else {
                crate::tracing::Purpose::Inbox
            }),
            user_msg_id_to_link: Some(&user_msg_id),
            attachment_hydrator: if heartbeat {
                None
            } else {
                self.turn.attachment_hydrator.as_ref()
            },
        });
        let result = if heartbeat {
            tokio::time::timeout(std::time::Duration::from_secs(120), execution)
                .await
                .unwrap_or_else(|_| Err(AppError::Provider("Heartbeat timed out".into())))
        } else {
            execution.await
        };
        process_guard.finish().await;
        let bus = self.upgrade_engine().and_then(|e| e.live_stream_bus());
        let response = match result {
            Ok(response) => {
                if let Some(bus) = bus {
                    bus.clear_completed(&conv_id, &run_id);
                }
                response
            }
            Err(error) => {
                if let Some(bus) = bus {
                    bus.reset(&conv_id, &run_id);
                }
                if stopped_by_abort(runtime.database_pool().as_ref(), &run_id).await {
                    let _ = runtime
                        .mark_failed(&run_id, super::OPERATOR_CANCELLED)
                        .await;
                    return Err(super::operator_cancelled());
                }
                let _ = runtime.mark_failed(&run_id, &error.to_string()).await;
                return Err(error);
            }
        };
        let snapshot = runtime.mark_completed(&run_id, &response.content).await?;
        if snapshot.state != crate::runtime::RunState::Completed {
            return Err(super::operator_cancelled());
        }
        if heartbeat {
            return self
                .deliver_heartbeat(&message, &response.content, previous)
                .await;
        }

        if group_input.is_some() {
            crate::groups::wakes::after_turn(&self.store, &message.id, &run_id, &response.content)
                .await?;
            return Ok(());
        }
        let mut quiet_routine = false;
        if let Some(loop_id) = message.loop_id.as_deref() {
            let store =
                crate::agent_loops::AgentLoopStore::new(self.turn.conversation.pool().clone());
            let quiet = provisional && crate::agent_loops::is_quiet_reply(&response.content);
            quiet_routine = quiet;
            let mut status = if quiet { "quiet" } else { "completed" };
            let delivered = match message.root_chat_conversation_id.as_deref() {
                Some(destination) => {
                    self.publish_routine_result(
                        destination,
                        &message.id,
                        Some(loop_id),
                        agent_name,
                        (!quiet).then_some(response.content.as_str()),
                    )
                    .await?
                }
                None => true,
            };
            if !delivered {
                status = "blocked";
            }
            let summary = if quiet || status == "blocked" {
                None
            } else {
                Some(title_from(&response.content))
            };
            store
                .finish_run_by_message(
                    loop_id,
                    &message.id,
                    status,
                    summary,
                    (status == "blocked").then_some("original chat is unavailable"),
                    chrono::Utc::now(),
                )
                .await?;
            if message.root_chat_conversation_id.is_some() {
                self.store.mark_processed(&message.id).await?;
                return Ok(());
            }
        }
        if quiet_routine {
            self.store.mark_processed(&message.id).await?;
            return Ok(());
        }
        let should_wake_sender = message.reply_to_message_id.is_none()
            && message.hop_count < MAX_MISSION_HOPS
            && self
                .turn
                .agent_manager
                .get_by_id(&message.from_agent)
                .is_some_and(|bot| bot.inbox_enabled);
        let reply_state = if should_wake_sender {
            AgentMessageState::Pending
        } else {
            AgentMessageState::Processed
        };
        let reply_to = if message.loop_id.is_some()
            || crate::bot_greeting::is_greeting_sender(&message.from_agent)
        {
            crate::team_ops::OPERATOR_ID.to_owned()
        } else {
            message.from_agent.clone()
        };
        let content = response.content.clone();
        let reply_opts = SendMessageOptions {
            from: agent_name.to_owned(),
            to: reply_to,
            content,
            state: reply_state,
            reply_to_message_id: Some(message.id.clone()),
            assignment_profile_id: message.assignment_profile_id.clone(),
            assignment_model: message.assignment_model.clone(),
            mission_id: message.mission_id.clone(),
            root_chat_conversation_id: message.root_chat_conversation_id.clone(),
            root_run_id: message.root_run_id.clone(),
            kind: Some(
                if self
                    .turn
                    .agent_manager
                    .get_by_id(&message.from_agent)
                    .is_some()
                {
                    "reply"
                } else {
                    "deliverable"
                }
                .to_owned(),
            ),
            hop_count: Some(message.hop_count.saturating_add(1)),
            outside_sources: source_reads.outside(),
            rich_content: response.rich_content.clone(),
            ..Default::default()
        };
        if message.loop_id.is_none()
            && (crate::channel_turn::channel_of_sender(&message.from_agent).is_some()
                || message.from_agent == crate::agent_message_store::TELEGRAM_CARD_SENDER)
        {
            self.store
                .complete_channel_request(&message.id, reply_opts)
                .await?;
        } else {
            self.store.complete_request(&message.id, reply_opts).await?;
        }
        Ok(())
    }

    async fn block_unavailable_routine(&self, message: &AgentMessage) -> Result<bool> {
        let (Some(loop_id), Some(destination)) = (
            message.loop_id.as_deref(),
            message.root_chat_conversation_id.as_deref(),
        ) else {
            return Ok(false);
        };
        if self
            .publish_routine_result(
                destination,
                &message.id,
                message.loop_id.as_deref(),
                &message.to_agent,
                None,
            )
            .await?
        {
            return Ok(false);
        }
        crate::agent_loops::AgentLoopStore::new(self.turn.conversation.pool())
            .finish_run_by_message(
                loop_id,
                &message.id,
                "blocked",
                None,
                Some("original chat is unavailable"),
                chrono::Utc::now(),
            )
            .await?;
        self.store.mark_processed(&message.id).await?;
        Ok(true)
    }

    async fn publish_routine_result(
        &self,
        destination: &str,
        receipt: &str,
        loop_id: Option<&str>,
        bot_id: &str,
        text: Option<&str>,
    ) -> Result<bool> {
        let pool = self.turn.conversation.pool();
        let policy = self.safety.notifications();
        let now = chrono::Utc::now();
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        let source_kind = "routine";
        let source_id = loop_id.unwrap_or(receipt);
        let target =
            crate::safety::destination_target_in(&mut tx, destination, Some(bot_id)).await?;
        let allowed = target.is_some();
        let mut inserted = false;
        if let (Some(target), Some(text)) = (target, text.filter(|t| !t.trim().is_empty())) {
            let decision = crate::safety::evaluate_proactive_in(
                &mut tx,
                &policy,
                destination,
                source_kind,
                source_id,
                bot_id,
                text,
                now,
            )
            .await?;
            if matches!(decision, crate::safety::DeliveryDecision::DeliverNow { .. }) {
                let msg_id = format!("routine-result:{receipt}");
                inserted = crate::safety::deliver_proactive_in(
                    &mut tx,
                    &self.turn.conversation,
                    &target,
                    destination,
                    bot_id,
                    &msg_id,
                    text,
                    None,
                    now,
                    true,
                )
                .await?;
                if inserted
                    && matches!(
                        target,
                        crate::safety::DestinationTarget::UserChat
                            | crate::safety::DestinationTarget::TelegramDm { .. }
                    )
                {
                    let run_id: Option<String> = sqlx::query_scalar(
                        "SELECT id FROM runtime_runs WHERE conversation_id=? ORDER BY created_at DESC LIMIT 1",
                    )
                    .bind(format!("routine:{receipt}"))
                    .fetch_optional(&mut *tx)
                    .await?;
                    if let Some(run_id) = run_id {
                        let message = Message::new(msg_id, Role::Assistant, text.to_owned());
                        rushdino_common::user_notifications::link_progress_final(
                            &mut tx,
                            destination,
                            &run_id,
                            &message,
                        )
                        .await?;
                    }
                }
            }
        }
        tx.commit().await?;
        if inserted {
            self.turn.conversation.notify_commit(destination);
        }
        Ok(allowed)
    }
}

/// Whether `run_id` stopped because it, or a run it belongs to, was aborted (by the operator,
/// or by a mission being deleted), rather than because the work failed.
async fn stopped_by_abort(pool: &sqlx::SqlitePool, run_id: &str) -> bool {
    sqlx::query_scalar::<_, bool>(
        "WITH RECURSIVE owners(id, parent_run_id, state, abort_requested) AS (\
           SELECT id, parent_run_id, state, abort_requested FROM runtime_runs WHERE id = ?1 \
           UNION ALL \
           SELECT r.id, r.parent_run_id, r.state, r.abort_requested \
           FROM runtime_runs r JOIN owners o ON r.id = o.parent_run_id\
         ) \
         SELECT EXISTS(SELECT 1 FROM owners WHERE abort_requested = 1 OR state = 'aborted')",
    )
    .bind(run_id)
    .fetch_one(pool)
    .await
    .unwrap_or(false)
}

#[cfg(test)]
#[path = "routing_tests.rs"]
mod routing_tests;

#[cfg(test)]
mod inbox_input_tests {
    use super::*;
    #[test]
    fn peer_turn_input_ignores_legacy_assignment_fields() {
        let message: AgentMessage = serde_json::from_value(serde_json::json!({
            "id": "m1",
            "from_agent": "main",
            "to_agent": "dev",
            "content": "Review the PR",
            "read": false,
            "created_at": "2026-01-01T00:00:00Z",
            "state": "pending",
            "kind": "review_request",
            "expected_proof": "test output",
            "boundaries": "crates/agent only",
            "artifact_refs": ["notes/pr.md"],
            "hop_count": 0,
            "outside_sources": []
        }))
        .unwrap();

        let prompt = peer_turn_input(&message, None, false, false);
        assert!(!prompt.contains("review_request"));
        assert!(!prompt.contains("test output"));
        assert!(!prompt.contains("crates/agent only"));
        assert!(prompt.contains("## Attached Artifacts\n\n- notes/pr.md"));
        assert!(prompt.contains("delivered back to main"));
    }

    #[test]
    fn peer_turn_input_preserves_channel_relay_on_follow_up() {
        let mut message: AgentMessage = serde_json::from_value(serde_json::json!({
            "id": "m2",
            "from_agent": "main",
            "to_agent": "dev",
            "content": "Follow up on channel question",
            "read": false,
            "created_at": "2026-01-01T00:00:00Z",
            "state": "pending",
            "kind": "question",
            "reply_to_message_id": "m1",
            "artifact_refs": [],
            "hop_count": 1,
            "outside_sources": []
        }))
        .unwrap();

        assert_eq!(peer_message(&message), PeerMessage::FollowUp);
        message.kind = "message".to_owned();
        assert_eq!(peer_message(&message), PeerMessage::FollowUp);
        let follow_up_relay = peer_turn_input(&message, Some("slack:c1"), false, false);
        assert!(follow_up_relay.contains(prompt!(channel.relay)));
        assert!(follow_up_relay.contains(&format!(prompt!(inbox.follow_up), "main")));

        let non_channel_follow_up = peer_turn_input(&message, None, false, false);
        assert!(!non_channel_follow_up.contains(prompt!(channel.relay)));
        assert!(non_channel_follow_up.contains(&format!(prompt!(inbox.follow_up), "main")));

        message.reply_to_message_id = None;
        assert_eq!(peer_message(&message), PeerMessage::New);
        let initial_relay = peer_turn_input(&message, Some("slack:c1"), false, false);
        assert!(initial_relay.contains(prompt!(channel.relay)));
        assert!(!initial_relay.contains(&format!(prompt!(inbox.follow_up), "main")));
    }
}
