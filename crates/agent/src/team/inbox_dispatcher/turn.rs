use std::sync::Arc;

use uuid::Uuid;

use rushdino_common::{
    chat_prompt,
    models::{Message, Role},
    AppError, Result,
};

use super::InboxDispatcher;
use crate::{
    agent_message_store::{AgentMessage, AgentMessageState, SendMessageOptions},
    background_processes::{reason, BackgroundProcesses},
    engine::{
        assistant_runs::forward_runtime_events_with_live_stream,
        bootstrap::{title_from, Audience, TurnContext, TurnScope},
        turn_pipeline::{
            assemble_turn_messages, prepare_prior_history, run_and_complete_turn,
            TurnExecutionInput,
        },
        AgentConfig,
    },
    runtime_context::{RootChat, ToolExecutionContext},
    team_inbox::MAX_MISSION_HOPS,
    tracing::{Attribution, ModelIdentity, SpanKind, SpanStart},
    usage_metrics_store::UsageMetricsStore,
};

async fn direct_peer_desktop(
    pool: &sqlx::SqlitePool,
    agent: &str,
    message: &AgentMessage,
    operator_chat: Option<&str>,
) -> Result<bool> {
    let home = crate::operator_chat::home_id(agent);
    if operator_chat != Some(home.as_str())
        || message.from_agent != crate::team_ops::OPERATOR_ID
        || message.to_agent != agent
        || message.kind != "request"
        || message.reply_to_message_id.is_some()
        || message.root_chat_conversation_id.is_some()
        || message.root_run_id.is_some()
        || message.loop_id.is_some()
        || message.hop_count != 0
        || !message.outside_sources.is_empty()
        || crate::caller::agent_turn(&message.content).is_some()
    {
        return Ok(false);
    }
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM conversations WHERE id=? AND kind='user' AND owner_id='local' AND source='desktop_peer' AND archived_at IS NULL)")
        .bind(home).fetch_one(pool).await?)
}

fn kind_guidance(kind: &str) -> &'static str {
    match kind {
        "handoff" => chat_prompt!(inbox.kind_handoff),
        "review_request" => chat_prompt!(inbox.kind_review_request),
        "question" => chat_prompt!(inbox.kind_question),
        "blocker" => chat_prompt!(inbox.kind_blocker),
        "deliverable" => chat_prompt!(inbox.kind_deliverable),
        _ => chat_prompt!(inbox.kind_request),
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
                let follow_up = format!(chat_prompt!(inbox.follow_up), message.from_agent);
                format!("{}\n{}", chat_prompt!(channel.relay), follow_up)
            } else {
                chat_prompt!(channel.relay).to_owned()
            }
        } else if message.reply_to_message_id.is_some() {
            format!(chat_prompt!(inbox.follow_up), message.from_agent)
        } else {
            format!(chat_prompt!(inbox.reply), message.from_agent)
        };
        let mut extra_blocks = Vec::new();
        if let Some(proof) = message
            .expected_proof
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            extra_blocks.push(format!("## Expected Proof\n\n{proof}"));
        }
        if let Some(boundaries) = message
            .boundaries
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            extra_blocks.push(format!("## Task Boundaries\n\n{boundaries}"));
        }
        if !message.artifact_refs.is_empty() {
            let list = message
                .artifact_refs
                .iter()
                .map(|p| format!("- {p}"))
                .collect::<Vec<_>>()
                .join("\n");
            extra_blocks.push(format!("## Attached Artifacts\n\n{list}"));
        }
        let extra_suffix = if extra_blocks.is_empty() {
            String::new()
        } else {
            format!("\n\n{}", extra_blocks.join("\n\n"))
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
                concat!(chat_prompt!(inbox.outside), "\n"),
                message.from_agent, sources
            )
        };
        let action_hint = format!("{}\n{}", kind_guidance(&message.kind), reply_hint);
        format!(
            chat_prompt!(inbox.message),
            message.from_agent,
            message.kind,
            message.id,
            message.mission_id.as_deref().unwrap_or("(none)"),
            message.created_at,
            outside_note,
            message.content,
            extra_suffix,
            action_hint
        )
    }
}

impl InboxDispatcher {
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

        let (provider, child_config, identity) =
            self.resolve_teammate_model(&template, &message).await?;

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
                    crate::groups::wakes::skip(&self.store, &message.id).await?;
                    return Ok(());
                }
            }
        } else {
            None
        };
        let conv_id = if let Some((id, _)) = &group_input {
            id.clone()
        } else if message.loop_id.is_some() {
            format!("routine:{}", message.id)
        } else {
            crate::agent_message_store::inbox_conversation_id(agent_name, queue_key)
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
        let from_trigger = crate::event_triggers::trigger_of_sender(&message.from_agent).is_some()
            || crate::event_triggers::trigger_of_conversation(&conv_id).is_some();
        let scoped_ctx = Arc::new(scoped_ctx);

        let provider_label = provider.label().to_owned();
        let active_model = child_config
            .model_override
            .clone()
            .unwrap_or_else(|| provider.model().to_owned());
        let model_key = format!("{provider_label}/{active_model}");
        let user_msg_id = format!("inbox-user:{}", message.id);
        let pool = self.turn.conversation.pool();
        let operator_chat_id = if message.from_agent == crate::team_ops::OPERATOR_ID
            && message.kind == "request"
            && message.reply_to_message_id.is_none()
        {
            match message.root_chat_conversation_id.as_deref() {
                None => Some(crate::operator_chat::home_id(agent_name)),
                Some(id) if crate::operator_chat::is_dm(agent_name, id) => Some(id.to_owned()),
                _ => None,
            }
        } else {
            None
        };
        let paired_dm = operator_chat_id
            .as_deref()
            .is_some_and(|id| crate::operator_chat::is_dm(agent_name, id))
            || (message.from_agent == crate::agent_message_store::TELEGRAM_CARD_SENDER
                && message
                    .root_chat_conversation_id
                    .as_deref()
                    .is_some_and(|id| crate::operator_chat::is_dm(agent_name, id)));
        let desktop_turn =
            direct_peer_desktop(&pool, agent_name, &message, operator_chat_id.as_deref()).await?;

        // Run independent pre-TTFT DB lookups & conversation setup concurrently.
        let (folder_res, prior_res, other_channel) = tokio::join!(
            crate::mission_folders::folder_for(&pool, message.mission_id.as_deref()),
            async {
                self.turn
                    .conversation
                    .create_agent_conversation_with_id(&conv_id, &format!("{agent_name}: inbox"))
                    .await?;
                prepare_prior_history(
                    &self.turn.conversation,
                    &conv_id,
                    &model_key,
                    std::slice::from_ref(&user_msg_id),
                )
                .await
            },
            crate::operator_chat::recent_context(&pool, agent_name, operator_chat_id.as_deref()),
        );
        // A turn on a Space file's mission works in, and writes only to, the Space folder.
        let (agent_workspace, workspace_fenced) = match folder_res? {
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
        let mut prior_history = prior_res?;
        prior_history.extend(other_channel?);
        if let Some(ctx) = &routine_ctx {
            prior_history.extend(ctx.ephemeral_messages.iter().cloned());
        }
        // Channel inbox receipts identify their own public conversation. Never inherit an
        // unrelated root chat for an outside-channel delivery.
        let channel_chat = crate::channel_turn::channel_of_sender(&message.from_agent)
            .map(crate::channel_turn::channel_conversation_id);
        let handoff_chat = channel_chat
            .as_deref()
            .or(operator_chat_id.as_deref())
            .or(message.root_chat_conversation_id.as_deref())
            .unwrap_or(&conv_id);
        let delivery_key = format!("inbox:{}", message.id);
        let system_msg = TurnContext {
            bot: &template,
            tools: &scoped_ctx,
            scope: TurnScope {
                event: &delivery_key,
                policy_key: &delivery_key,
                chat: handoff_chat,
                mission: message.mission_id.as_deref(),
                receipt: (message.loop_id.is_none() && channel_chat.is_some())
                    .then_some(message.id.as_str()),
                audience: if outside {
                    Audience::Outside
                } else if from_trigger {
                    Audience::Team
                } else {
                    Audience::Personal
                },
            },
            source: if paired_dm {
                Some(rushdino_common::models::TELEGRAM_DM_SOURCE)
            } else if desktop_turn {
                Some("desktop_peer")
            } else if group_input.is_some() {
                Some("group")
            } else {
                None
            },
            selected: &routine_skills,
            project: workspace_fenced.then_some(agent_workspace.as_path()),
        }
        .prepare(
            &pool,
            crate::pinned_instructions::PinnedInstructions::new(
                pool.clone(),
                self.turn.config.pinned_instructions_max_chars,
            ),
            &mut prior_history,
        )
        .await?;

        let provisional = routine_ctx.as_ref().is_some_and(|ctx| ctx.quiet);
        let same_thread = routine_ctx.as_ref().is_some_and(|ctx| ctx.same_thread);
        let is_operator_direct = matches!(message.from_agent.as_str(), "operator" | "user");
        let mut user_content = if is_operator_direct {
            message.content.clone()
        } else if crate::bot_greeting::is_greeting_sender(&message.from_agent) {
            crate::bot_greeting::turn_input()
        } else if let Some((_, input)) = &group_input {
            input.to_owned()
        } else if message.from_agent == crate::agent_message_store::TELEGRAM_CARD_SENDER {
            crate::agent_message_store::telegram_card_input(&message.content)
        } else if from_trigger && channel.is_none() {
            crate::event_triggers::trigger_turn_input(
                message.channel_card.as_deref(),
                &message.content,
            )
        } else {
            peer_turn_input(&message, channel, provisional, same_thread)
        };
        let group_task = !outside
            && group_input.is_none()
            && !from_trigger
            && crate::group_work::attach_discussion(&pool, &message, &mut user_content).await?;
        if !outside
            && !is_operator_direct
            && group_input.is_none()
            && !from_trigger
            && message.loop_id.is_none()
        {
            match crate::team_board::board_context(pool.clone(), agent_name, &message.id).await {
                Ok(Some(board)) => {
                    let mut notes =
                        Message::new(format!("board:{}", message.id), Role::User, board);
                    notes.is_ephemeral = Some(true);
                    prior_history.push(notes);
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(agent = agent_name, %error, "could not read task notes")
                }
            }
        }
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
        } else if operator_chat_id.is_some() {
            TurnService::Desktop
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
        let span_name = format!("inbox: {}", template.slug);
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

        let (tracked_run_id, event_tx, forwarder) = if let Some(runtime) = self.runtime.as_ref() {
            let run_id = Uuid::new_v4().to_string();
            let registered = runtime
                .insert_traced_assistant_run(
                    &run_id,
                    crate::runtime::AssistantRunParams {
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
                            source: Some(if message.loop_id.is_some() {
                                "routine".to_owned()
                            } else {
                                format!("agent:{agent_name}")
                            }),
                        },
                        parent_session_id: message.root_chat_conversation_id.as_deref(),
                        parent_run_id: message.root_run_id.as_deref(),
                        selected_skills: &routine_skills,
                    },
                    trace.trace_id.clone(),
                )
                .await
                .is_ok();
            if registered {
                if message.loop_id.is_none()
                    && crate::channel_turn::channel_of_sender(&message.from_agent).is_none()
                    && message.from_agent != crate::agent_message_store::TELEGRAM_CARD_SENDER
                {
                    sqlx::query("INSERT OR REPLACE INTO peer_inbox_runs (message_id, run_id) VALUES (?1, ?2)")
                        .bind(&message.id).bind(&run_id).execute(self.store.pool().as_ref()).await?;
                }
                let _ = runtime
                    .mark_running(&run_id, "Inbox message entered active execution.")
                    .await;
                let (tx, rx) = tokio::sync::mpsc::channel(64);
                let rt = runtime.clone();
                let rid = run_id.clone();
                let event_conv_id = conv_id.clone();
                let live_stream = self.upgrade_engine().and_then(|e| e.live_stream_bus());
                let handle = tokio::spawn(async move {
                    forward_runtime_events_with_live_stream(
                        rt,
                        rid,
                        Some(event_conv_id),
                        live_stream,
                        rx,
                    )
                    .await;
                });
                if message.loop_id.is_some() {
                    drop(tx);
                    (Some(run_id), None, Some(handle))
                } else {
                    (Some(run_id), Some(tx), Some(handle))
                }
            } else {
                (None, None, None)
            }
        } else {
            (None, None, None)
        };

        let effective_run_id = tracked_run_id
            .clone()
            .unwrap_or_else(|| format!("inbox:{}", message.id));
        sqlx::query("INSERT INTO context_handoff_run_events(run_id,event_id) VALUES(?,?) ON CONFLICT(run_id) DO UPDATE SET event_id=excluded.event_id")
            .bind(&effective_run_id).bind(&delivery_key).execute(pool.as_ref()).await?;
        let run_pool = tracked_run_id
            .as_ref()
            .and(self.runtime.as_ref())
            .map(|runtime| runtime.database_pool());
        let cancellation_token = match (self.runtime.as_ref(), tracked_run_id.as_deref()) {
            (Some(runtime), Some(rid)) => Some(runtime.cancellation_token(rid).await),
            _ => None,
        };
        let operator_messages = if let Some(conversation_id) = &operator_chat_id {
            let said_at = chrono::DateTime::parse_from_rfc3339(&message.created_at)
                .map_err(|error| {
                    AppError::Agent(format!("invalid operator message time: {error}"))
                })?
                .with_timezone(&chrono::Utc);
            vec![crate::runtime_context::OperatorMessage {
                id: message.id.clone(),
                text: message.content.clone(),
                conversation_id: conversation_id.clone(),
                said_at,
            }]
        } else {
            Vec::new()
        };
        // A run woken by outside words (an outside chat, an event, a card selection), or by a
        // teammate whose run had read them, carries that on to what it sends.
        let source_reads = crate::source_reads::SourceReads::default();
        for source in &message.outside_sources {
            source_reads.record_outside(source);
        }
        if from_channel
            || from_trigger
            || message.from_agent == crate::agent_message_store::TELEGRAM_CARD_SENDER
        {
            source_reads.record_outside(&message.from_agent);
        }
        let mut child_ctx = ToolExecutionContext {
            desktop_turn,
            operator_messages: Arc::new(std::sync::RwLock::new(operator_messages)),
            source_reads: source_reads.clone(),
            tool_call_id: None,
            actor_id: agent_name.to_owned(),
            action_request: operator_chat_id
                .as_ref()
                .map(|_| Arc::from(message.content.as_str())),
            generated_channel_images: None,
            internal_peer_assignment: !group_task
                && group_input.is_none()
                && !outside
                && !from_trigger
                && message.loop_id.is_none()
                && message.outside_sources.is_empty()
                && message.reply_to_message_id.is_none()
                && matches!(message.kind.as_str(), "request" | "handoff")
                && self
                    .turn
                    .agent_manager
                    .get_by_id(&message.from_agent)
                    .is_some(),
            group_task_receipt: group_task.then(|| message.id.clone()),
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
            run_id: Some(effective_run_id.clone()),
            delegation_depth: 0,
            turn: crate::caller::Turn::Agent,
            workspace_override: Some(agent_workspace),
            workspace_fenced,
            root_run_id: message.root_run_id.clone(),
            root_chat,
            operator_chat_id,
            parent_context: Some(format!(
                "Inbox message from {} ({})",
                message.from_agent, message.id
            )),
            mission_id: message.mission_id.clone(),
            hop_count: message.hop_count,
            turn_provider: Some(provider.clone()),
            turn_model: Some(active_model.to_owned()),
            run_pool,
            cancellation_token,
            pause_operator: message
                .loop_id
                .is_some()
                .then(|| self.turn.operator.clone())
                .flatten(),
            loop_id: message.loop_id.clone(),
            ..Default::default()
        };
        child_ctx.channel_group = crate::channel_turn::serves_channel_group(
            self.turn.conversation.pool().as_ref(),
            &child_ctx,
        )
        .await;

        let mut process_guard =
            DelegationProcessGuard::new(self.processes.clone(), effective_run_id.clone());
        let mut usage_metrics = UsageMetricsStore::new(self.turn.conversation.pool().clone());
        if let Some(runtime) = self.runtime.as_ref() {
            usage_metrics = usage_metrics.with_commit_notifier(runtime.commit_notifier());
        }
        let result = run_and_complete_turn(TurnExecutionInput {
            provider,
            tool_registry: registry,
            session_ctx: scoped_ctx,
            tool_context: &child_ctx,
            messages,
            config: &child_config,
            event_tx,
            forwarder,
            effective_run_id: &effective_run_id,
            tracked_run_id: tracked_run_id.as_deref(),
            publish_run_output: tracked_run_id.is_some(),
            conversation: &self.turn.conversation,
            conversation_id: &conv_id,
            opening_ids: &opening,
            usage_metrics: &usage_metrics,
            metrics_identity: &metrics_identity,
            // Preserve the exact inbox receipt and reply for later, owner-scoped attribution.
            tracer: (!outside && !from_trigger && message.outside_sources.is_empty())
                .then_some(trace.store.as_ref()),
            trace: &trace,
            trace_purpose: Some(crate::tracing::Purpose::Inbox),
            user_msg_id_to_link: Some(&user_msg_id),
            attachment_hydrator: self.turn.attachment_hydrator.as_ref(),
        })
        .await;
        process_guard.finish().await;
        let response = match result {
            Ok(response) => {
                if let (Some(bus), Some(rid)) = (
                    self.upgrade_engine().and_then(|e| e.live_stream_bus()),
                    tracked_run_id.as_deref(),
                ) {
                    bus.clear_completed(&conv_id, rid);
                }
                response
            }
            Err(error) => {
                if let (Some(bus), Some(rid)) = (
                    self.upgrade_engine().and_then(|e| e.live_stream_bus()),
                    tracked_run_id.as_deref(),
                ) {
                    bus.reset(&conv_id, rid);
                }
                if let (Some(runtime), Some(rid)) =
                    (self.runtime.as_ref(), tracked_run_id.as_deref())
                {
                    if stopped_by_abort(runtime.database_pool().as_ref(), rid).await {
                        let _ = runtime.mark_failed(rid, super::OPERATOR_CANCELLED).await;
                        return Err(super::operator_cancelled());
                    }
                    let _ = runtime.mark_failed(rid, &error.to_string()).await;
                }
                return Err(error);
            }
        };
        if let (Some(runtime), Some(rid)) = (self.runtime.as_ref(), tracked_run_id.as_deref()) {
            let _ = runtime.mark_completed(rid, &response.content).await;
        }

        if group_input.is_some() {
            crate::groups::wakes::after_turn(&self.store, &message.id, &response.content).await?;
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
        self.settle_board_task(agent_name, &message).await;
        let sender_is_enabled_teammate = !self.turn.agent_manager.is_main(&message.from_agent)
            && self
                .turn
                .agent_manager
                .get_by_id(&message.from_agent)
                .is_some_and(|agent| agent.inbox_enabled);
        let should_wake_sender = message.reply_to_message_id.is_none()
            && ((self.turn.agent_manager.is_main(&message.from_agent) && self.has_engine())
                || (sender_is_enabled_teammate && message.hop_count < MAX_MISSION_HOPS));
        let reply_state = if should_wake_sender {
            AgentMessageState::Pending
        } else {
            AgentMessageState::Processed
        };
        let deliverable_to = if message.loop_id.is_some()
            || crate::bot_greeting::is_greeting_sender(&message.from_agent)
        {
            crate::team_ops::OPERATOR_ID.to_owned()
        } else {
            message.from_agent.clone()
        };
        let mut content = response.content.clone();
        if should_wake_sender && deliverable_to == message.from_agent {
            if let Some(request) = crate::team_board::completion_review(
                pool.clone(),
                &message.id,
                agent_name,
                &deliverable_to,
            )
            .await?
            {
                content.push_str("\n\n");
                content.push_str(&request);
            }
        }
        let reply_opts = SendMessageOptions {
            from: agent_name.to_owned(),
            to: deliverable_to,
            content,
            state: reply_state,
            reply_to_message_id: Some(message.id.clone()),
            assignment_profile_id: message.assignment_profile_id.clone(),
            assignment_model: message.assignment_model.clone(),
            mission_id: message.mission_id.clone(),
            root_chat_conversation_id: message.root_chat_conversation_id.clone(),
            root_run_id: message.root_run_id.clone(),
            kind: Some("deliverable".to_owned()),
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
        self.log_task(agent_name, &message, &user_content, &response.content)
            .await;
        Ok(())
    }

    /// Appends a finished inbox turn to the bot's task log.
    async fn log_task(&self, agent_name: &str, message: &AgentMessage, task: &str, outcome: &str) {
        let space = crate::memory_scope::project_for(
            self.store.pool().as_ref(),
            message.mission_id.as_deref(),
        )
        .await
        .unwrap_or_default();
        let entry = crate::agent_task_memory::TaskEntry {
            mission_id: message.mission_id.as_deref(),
            space_id: space.as_deref(),
            task,
            outcome,
        };
        if let Err(e) = self.task_memory.append_task(agent_name, entry).await {
            tracing::warn!(agent = agent_name, error = %e, "failed to write inbox task log");
        }
    }

    /// Settles the board task a finished turn carried (the bot marks it itself; an unmarked
    /// task goes to review) and hands the bot its next backlog task when it marked it done.
    async fn settle_board_task(&self, agent_name: &str, message: &AgentMessage) {
        match crate::team_board::settle_and_pull(
            self.turn.conversation.pool().clone(),
            &self.store,
            agent_name,
            message,
        )
        .await
        {
            Ok(crate::team_board::AfterTurn::Pulled { next, .. }) => {
                tracing::info!(agent = agent_name, task = %next.id, "bot pulled its next board task");
            }
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(agent = agent_name, message_id = %message.id, %error, "could not settle board task");
            }
        }
    }

    #[cfg(test)]
    pub(super) async fn process_main_message(&self, message: AgentMessage) -> Result<()> {
        self.process_main_messages(vec![message]).await
    }

    pub(super) async fn process_main_messages(&self, messages: Vec<AgentMessage>) -> Result<()> {
        if messages.len() == 1 {
            if self.block_unavailable_routine(&messages[0]).await? {
                return Ok(());
            }
            if let Some(loop_id) = messages[0].loop_id.as_deref() {
                if let Err(err) = crate::agent_loops::prepare_routine_execution(
                    self.turn.conversation.pool().as_ref(),
                    self.turn.skills.as_ref(),
                    loop_id,
                )
                .await
                {
                    crate::agent_loops::AgentLoopStore::new(self.turn.conversation.pool().clone())
                        .finish_run_by_message(
                            loop_id,
                            &messages[0].id,
                            "blocked",
                            None,
                            Some(&err.to_string()),
                            chrono::Utc::now(),
                        )
                        .await?;
                    self.store.mark_processed(&messages[0].id).await?;
                    return Ok(());
                }
            }
        }
        if messages.len() == 1
            && crate::groups::wakes::is_group_sender(&messages[0].from_agent)
            && crate::groups::wakes::turn_input(self.store.pool().as_ref(), &messages[0].id)
                .await?
                .is_none()
        {
            crate::groups::wakes::skip(&self.store, &messages[0].id).await?;
            return Ok(());
        }
        let Some(engine) = self.upgrade_engine() else {
            for message in &messages {
                self.store.requeue(&message.id).await?;
            }
            return Err(AppError::Agent(
                "main engine unavailable; message requeued".to_owned(),
            ));
        };
        let (reply, provisional) = engine.wake_main_from_inbox_batch(&messages).await?;
        let pool = self.turn.conversation.pool();
        for message in &messages {
            // Main's answer to an outside chat goes back to it, like a teammate's (channels.md).
            let from_channel = crate::channel_turn::channel_of_sender(&message.from_agent)
                .is_some()
                || message.from_agent == crate::agent_message_store::TELEGRAM_CARD_SENDER;
            if from_channel {
                self.store
                    .complete_channel_request(
                        &message.id,
                        SendMessageOptions {
                            from: self.turn.agent_manager.get_main().id,
                            to: message.from_agent.clone(),
                            content: reply.clone(),
                            state: AgentMessageState::Processed,
                            reply_to_message_id: Some(message.id.clone()),
                            mission_id: message.mission_id.clone(),
                            root_chat_conversation_id: message.root_chat_conversation_id.clone(),
                            root_run_id: message.root_run_id.clone(),
                            kind: Some("deliverable".to_owned()),
                            hop_count: Some(message.hop_count.saturating_add(1)),
                            ..Default::default()
                        },
                    )
                    .await?;
            }
            if let Some(loop_id) = message.loop_id.as_deref() {
                let store = crate::agent_loops::AgentLoopStore::new(pool.clone());
                let quiet = provisional && crate::agent_loops::is_quiet_reply(&reply);
                let destination = message
                    .root_chat_conversation_id
                    .as_deref()
                    .unwrap_or(rushdino_common::models::DESKTOP_CONVERSATION_ID);
                let delivered = self
                    .publish_routine_result(
                        destination,
                        &message.id,
                        Some(loop_id),
                        &self.turn.agent_manager.get_main().id,
                        (!quiet).then_some(reply.as_str()),
                    )
                    .await?;
                let status = if !delivered {
                    "blocked"
                } else if quiet {
                    "quiet"
                } else {
                    "completed"
                };
                let summary = if quiet || !delivered {
                    None
                } else if reply.trim().is_empty() {
                    Some("Dispatched to Dino".to_owned())
                } else {
                    Some(title_from(&reply).to_owned())
                };
                store
                    .finish_run_by_message(
                        loop_id,
                        &message.id,
                        status,
                        summary.as_deref(),
                        (!delivered).then_some("original chat is unavailable"),
                        chrono::Utc::now(),
                    )
                    .await?;
            }
            if crate::groups::wakes::is_group_sender(&message.from_agent) {
                crate::groups::wakes::after_turn(&self.store, &message.id, &reply).await?;
            }
            if !from_channel && !crate::groups::wakes::is_group_sender(&message.from_agent) {
                self.store.mark_processed(&message.id).await?;
            }
            self.settle_board_task(&self.turn.agent_manager.get_main().id, message)
                .await;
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
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        let is_goal = match loop_id {
            Some(id) => {
                sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS(SELECT 1 FROM agent_loop_goals WHERE loop_id = ?1)",
                )
                .bind(id)
                .fetch_one(&mut *tx)
                .await?
            }
            None => false,
        };
        let source_kind = if is_goal { "goal" } else { "routine" };
        let source_id = loop_id.unwrap_or(receipt);
        if let Some(channel_id) = crate::channel_turn::channel_of_conversation(destination) {
            let allowed: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM channels WHERE id=?1 AND state='active')",
            )
            .bind(channel_id)
            .fetch_one(&mut *tx)
            .await?;
            let mut inserted = false;
            if let Some(text) = text.filter(|t| allowed && !t.trim().is_empty()) {
                let decision = crate::safety::evaluate_proactive_in(
                    &mut tx,
                    &policy,
                    destination,
                    source_kind,
                    source_id,
                    bot_id,
                    text,
                    chrono::Utc::now(),
                )
                .await?;
                if matches!(decision, crate::safety::DeliveryDecision::DeliverNow { .. }) {
                    let source_ref = format!("routine-result:{receipt}");
                    let now = chrono::Utc::now().to_rfc3339();
                    let res = sqlx::query(
                        "INSERT OR IGNORE INTO channel_messages \
                         (id, channel_id, direction, bot_id, text, state, source_ref, created_at, updated_at) \
                         VALUES (?1, ?2, 'out', ?3, ?4, 'pending', ?5, ?6, ?6)",
                    )
                    .bind(Uuid::new_v4().to_string())
                    .bind(channel_id)
                    .bind(bot_id)
                    .bind(text)
                    .bind(&source_ref)
                    .bind(&now)
                    .execute(&mut *tx)
                    .await?;
                    inserted = res.rows_affected() > 0;
                }
            }
            tx.commit().await?;
            if inserted {
                self.turn.conversation.notify_commit(destination);
            }
            return Ok(allowed);
        }
        let allowed: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM conversations WHERE id=? AND owner_id='local' \
             AND source IN ('desktop','session','desktop_peer','telegram_dm') AND archived_at IS NULL)",
        )
        .bind(destination)
        .fetch_one(&mut *tx)
        .await?;
        let mut inserted = false;
        if let Some(text) = text.filter(|t| allowed && !t.trim().is_empty()) {
            let decision = crate::safety::evaluate_proactive_in(
                &mut tx,
                &policy,
                destination,
                source_kind,
                source_id,
                bot_id,
                text,
                chrono::Utc::now(),
            )
            .await?;
            if matches!(decision, crate::safety::DeliveryDecision::DeliverNow { .. }) {
                let message = Message::new(
                    format!("routine-result:{receipt}"),
                    Role::Assistant,
                    text.to_owned(),
                );
                inserted = self
                    .turn
                    .conversation
                    .insert_message(&mut tx, destination, &message, true)
                    .await?;
                if inserted {
                    let run_id: Option<String> = sqlx::query_scalar("SELECT id FROM runtime_runs WHERE conversation_id=? ORDER BY created_at DESC LIMIT 1")
                        .bind(format!("routine:{receipt}"))
                        .fetch_optional(&mut *tx).await?;
                    if let Some(run_id) = run_id {
                        rushdino_common::user_notifications::link_progress_final(
                            &mut tx,
                            destination,
                            &run_id,
                            &message,
                        )
                        .await?;
                    }
                    sqlx::query("UPDATE conversations SET updated_at=? WHERE id=?")
                        .bind(chrono::Utc::now().to_rfc3339())
                        .bind(destination)
                        .execute(&mut *tx)
                        .await?;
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

struct DelegationProcessGuard {
    processes: Option<Arc<BackgroundProcesses>>,
    run_id: String,
    cleaned: bool,
}

impl DelegationProcessGuard {
    fn new(processes: Option<Arc<BackgroundProcesses>>, run_id: String) -> Self {
        Self {
            processes,
            run_id,
            cleaned: false,
        }
    }

    async fn finish(&mut self) {
        if self.cleaned {
            return;
        }
        self.cleaned = true;
        if let Some(processes) = self.processes.take() {
            processes
                .stop_run(&self.run_id, reason::DELEGATION_ENDED)
                .await;
        }
    }
}

impl Drop for DelegationProcessGuard {
    fn drop(&mut self) {
        if self.cleaned {
            return;
        }
        self.cleaned = true;
        if let Some(processes) = self.processes.take() {
            let run_id = std::mem::take(&mut self.run_id);
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    processes.stop_run(&run_id, reason::DELEGATION_ENDED).await;
                });
            }
        }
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
mod direct_desktop_tests {
    use super::*;

    #[tokio::test]
    async fn only_direct_local_peer_home_can_request_desktop_work() {
        let pool = rushdino_common::test_db::memory_pool().await.unwrap();
        sqlx::query("INSERT INTO conversations (id, title, kind, owner_id, source, created_at, updated_at) VALUES ('desktop-peer:peer','peer','user','local','desktop_peer','now','now')")
            .execute(&pool).await.unwrap();
        let mut message: AgentMessage = serde_json::from_value(serde_json::json!({
            "id":"m", "from_agent":"operator", "to_agent":"peer", "content":"work",
            "read":false, "created_at":"now", "state":"pending", "kind":"request",
            "artifact_refs":[], "hop_count":0, "outside_sources":[]
        }))
        .unwrap();
        let home = Some("desktop-peer:peer");
        assert!(direct_peer_desktop(&pool, "peer", &message, home)
            .await
            .unwrap());
        assert!(
            !direct_peer_desktop(&pool, "peer", &message, Some("telegram-dm:peer:1:2"))
                .await
                .unwrap()
        );
        message.outside_sources.push("channel".into());
        assert!(!direct_peer_desktop(&pool, "peer", &message, home)
            .await
            .unwrap());
        message.outside_sources.clear();
        message.loop_id = Some("routine".into());
        assert!(!direct_peer_desktop(&pool, "peer", &message, home)
            .await
            .unwrap());
        message.loop_id = None;
        message.root_run_id = Some("delegated".into());
        assert!(!direct_peer_desktop(&pool, "peer", &message, home)
            .await
            .unwrap());
        message.root_run_id = None;
        message.from_agent = "other".into();
        assert!(!direct_peer_desktop(&pool, "peer", &message, home)
            .await
            .unwrap());
        message.from_agent = "operator".into();
        message.content = crate::caller::turn_input(
            Some(&crate::caller::Caller {
                actor: "other".into(),
                ..Default::default()
            }),
            "forwarded work",
        );
        assert!(!direct_peer_desktop(&pool, "peer", &message, home)
            .await
            .unwrap());
        message.content = "work".into();
        sqlx::query("UPDATE conversations SET owner_id='other' WHERE id='desktop-peer:peer'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(!direct_peer_desktop(&pool, "peer", &message, home)
            .await
            .unwrap());
    }

    #[test]
    fn peer_turn_input_includes_kind_guidance_and_structured_sections() {
        let mut message: AgentMessage = serde_json::from_value(serde_json::json!({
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
        assert!(prompt.contains(chat_prompt!(inbox.kind_review_request)));
        assert!(prompt.contains("## Expected Proof\n\ntest output"));
        assert!(prompt.contains("## Task Boundaries\n\ncrates/agent only"));
        assert!(prompt.contains("## Attached Artifacts\n\n- notes/pr.md"));
        assert!(prompt.contains("delivered back to main"));

        message.kind = "blocker".to_owned();
        assert_eq!(
            kind_guidance(&message.kind),
            chat_prompt!(inbox.kind_blocker)
        );
        message.kind = "handoff".to_owned();
        assert_eq!(
            kind_guidance(&message.kind),
            chat_prompt!(inbox.kind_handoff)
        );
        message.kind = "question".to_owned();
        assert_eq!(
            kind_guidance(&message.kind),
            chat_prompt!(inbox.kind_question)
        );
        message.kind = "deliverable".to_owned();
        assert_eq!(
            kind_guidance(&message.kind),
            chat_prompt!(inbox.kind_deliverable)
        );
        message.kind = "unknown_kind".to_owned();
        assert_eq!(
            kind_guidance(&message.kind),
            chat_prompt!(inbox.kind_request)
        );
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

        let follow_up_relay = peer_turn_input(&message, Some("slack:c1"), false, false);
        assert!(follow_up_relay.contains(chat_prompt!(channel.relay)));
        assert!(follow_up_relay.contains(&format!(chat_prompt!(inbox.follow_up), "main")));

        let non_channel_follow_up = peer_turn_input(&message, None, false, false);
        assert!(!non_channel_follow_up.contains(chat_prompt!(channel.relay)));
        assert!(non_channel_follow_up.contains(&format!(chat_prompt!(inbox.follow_up), "main")));

        message.reply_to_message_id = None;
        let initial_relay = peer_turn_input(&message, Some("slack:c1"), false, false);
        assert!(initial_relay.contains(chat_prompt!(channel.relay)));
        assert!(!initial_relay.contains(&format!(chat_prompt!(inbox.follow_up), "main")));
    }
}
