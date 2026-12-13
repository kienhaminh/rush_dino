use rushdino_common::{
    models::{Message, Role, TELEGRAM_DM_SOURCE},
    AppError, Result,
};

use super::{AdmissionOrigin, PreparedTurn};
use crate::{
    background_scope::BackgroundKind,
    caller::{self, Turn},
    engine::AgentEngine,
};

/// Direct operator turns on Home, general sessions and paired Telegram DMs run as `Turn::Main`.
/// Background sessions always get `Turn::Background`, and untrusted admissions or external
/// channels (`source == "channel"`) never receive `Turn::Main` authority (ADR 0064, 0013).
pub(super) fn resolve_turn(
    origin: AdmissionOrigin,
    background: Option<BackgroundKind>,
    conversation_source: Option<&str>,
) -> Turn {
    if background.is_some()
        || conversation_source == Some("background")
        || origin == AdmissionOrigin::Background
    {
        return Turn::Background;
    }
    match (origin, conversation_source) {
        (AdmissionOrigin::DirectOperator, Some("desktop" | "session" | TELEGRAM_DM_SOURCE)) => {
            Turn::Main
        }
        (AdmissionOrigin::DirectOperator, _) => Turn::Agent,
        (
            AdmissionOrigin::Untrusted
            | AdmissionOrigin::Routine(_)
            | AdmissionOrigin::TelegramCardSelection
            | AdmissionOrigin::ChannelMessage(_),
            _,
        ) => Turn::Agent,
        (AdmissionOrigin::Background, _) => Turn::Background,
    }
}

impl AgentEngine {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn prepare_assistant_turn(
        &self,
        run_id: &str,
        conversation_id: &str,
        user_input: &str,
        origin: AdmissionOrigin,
        provider_name: &str,
        model: &str,
        selected_skills: &[crate::skill_manager::LoadedSkill],
        persist_user_message: bool,
        mission_id: Option<&str>,
    ) -> Result<PreparedTurn> {
        let (background, mut excluded_ids, source, run_snapshot) = tokio::try_join!(
            self.background_kind(conversation_id),
            async {
                sqlx::query_scalar::<_, String>(
                    "SELECT message_id FROM run_steering WHERE run_id=?",
                )
                .bind(run_id)
                .fetch_all(self.pool.as_ref())
                .await
                .map_err(AppError::from)
            },
            async {
                sqlx::query_scalar::<_, Option<String>>(
                    "SELECT source FROM conversations WHERE id=?",
                )
                .bind(conversation_id)
                .fetch_optional(self.pool.as_ref())
                .await
                .map(|opt| opt.flatten())
                .map_err(AppError::from)
            },
            self.runtime.get_run(run_id),
        )?;
        let model_key = format!("{provider_name}/{model}");
        let turn = resolve_turn(origin, background, source.as_deref());
        let speaks_for_user = caller::agent_turn(user_input).is_none();
        let operator_chat_id = (turn == Turn::Main
            && speaks_for_user
            && (conversation_id == rushdino_common::models::DESKTOP_CONVERSATION_ID
                || crate::operator_chat::is_dm("main", conversation_id)))
        .then_some(conversation_id);
        let request_id = match origin {
            AdmissionOrigin::ChannelMessage(receipt) => receipt.to_string(),
            _ => run_id.to_owned(),
        };
        excluded_ids.push(request_id.clone());
        let outside = source.as_deref() == Some("channel")
            || origin == AdmissionOrigin::TelegramCardSelection;
        let (prior_res, system_res, recall_hint, other_channel) = tokio::join!(
            crate::engine::turn_pipeline::prepare_prior_history(
                &self.conversation,
                conversation_id,
                &model_key,
                &excluded_ids,
            ),
            self.build_conversation_system_prompt(
                selected_skills,
                background,
                if outside {
                    Some("channel")
                } else {
                    source.as_deref()
                },
                turn == Turn::Main
            ),
            async {
                if outside {
                    return None;
                }
                crate::engine::turn_pipeline::build_recall_hint(
                    self.pool.as_ref(),
                    "main",
                    mission_id,
                    user_input,
                )
                .await
            },
            crate::operator_chat::recent_context(self.pool.as_ref(), "main", operator_chat_id),
        );
        let mut prior_history = prior_res?;
        prior_history.extend(other_channel?);
        let mut system_message = system_res?;
        let hub_timing = rushdino_common::timing::Stage::new("context_hub", "prepare");
        let handoff = crate::context_handoff::snapshot_with_receipt(
            &self.pool,
            &format!("run:{run_id}"),
            "main",
            Some(conversation_id),
            mission_id,
            match origin {
                AdmissionOrigin::ChannelMessage(receipt) => Some(receipt.to_string()),
                _ => None,
            }
            .as_deref(),
        )
        .await?;
        if !handoff.is_empty() {
            let mut data = Message::new(format!("handoff:{run_id}"), Role::User, handoff);
            data.is_ephemeral = Some(true);
            prior_history.push(data);
        }
        system_message.content.push_str(
            &crate::context_policy::for_turn(
                &self.pool,
                run_id,
                "main",
                conversation_id,
                mission_id,
            )
            .await?,
        );
        hub_timing.finish();
        if let (AdmissionOrigin::ChannelMessage(receipt), Some(channel_id)) = (
            origin,
            crate::channel_turn::channel_of_conversation(conversation_id),
        ) {
            if let Some(memory) = crate::channel_memory::chat_memory(&self.pool, channel_id).await?
            {
                prior_history.push(memory);
            }
            if let Some(discussion) = crate::channel_discussion::recent_discussion(
                &self.pool,
                channel_id,
                &receipt.to_string(),
            )
            .await?
            {
                system_message
                    .content
                    .push_str(crate::channel_turn::GROUP_PARTICIPATION);
                prior_history.push(discussion);
            }
        }
        use crate::bot_identity::TurnService;
        let desktop_turn = turn == Turn::Main
            && speaks_for_user
            && matches!(source.as_deref(), Some("desktop" | "session"));
        let service = match source.as_deref() {
            Some("channel") => crate::channel_turn::channel_of_conversation(conversation_id)
                .map_or(TurnService::Internal, TurnService::Channel),
            Some(TELEGRAM_DM_SOURCE) if crate::operator_chat::is_dm("main", conversation_id) => {
                TurnService::TelegramDm
            }
            Some("desktop" | "session") if origin == AdmissionOrigin::DirectOperator => {
                TurnService::Desktop
            }
            _ => TurnService::Internal,
        };
        let identity = crate::engine::turn_pipeline::add_personal_context(
            &self.pool,
            "main",
            service,
            &mut system_message,
            &mut prior_history,
        )
        .await?;
        if let Some(trace) = crate::tracing::scope::current() {
            crate::bot_identity::bind_turn(&trace, "main", &identity, &request_id).await;
        }
        let mut user_msg = Message::new(request_id, Role::User, user_input);
        user_msg.created_at = chrono::DateTime::parse_from_rfc3339(&run_snapshot.created_at)
            .map_err(|error| AppError::Agent(format!("invalid run admission time: {error}")))?
            .with_timezone(&chrono::Utc);
        if persist_user_message {
            self.conversation
                .save_message_idempotent(conversation_id, &user_msg)
                .await?;
        } else {
            user_msg.is_ephemeral = Some(true);
        }
        let user_msg_id = user_msg.id.clone();
        let (messages, opening_ids) = crate::engine::turn_pipeline::assemble_turn_messages(
            system_message,
            prior_history,
            recall_hint,
            user_msg,
        );
        Ok(PreparedTurn {
            messages,
            opening_ids,
            user_msg_id,
            background,
            turn,
            desktop_turn,
            operator_chat_id: operator_chat_id.map(str::to_owned),
        })
    }
}
