use rushdino_common::{
    models::{Message, Role, TELEGRAM_DM_SOURCE},
    AppError, Result,
};

use super::{AdmissionOrigin, PreparedTurn};
use crate::{
    background_scope::BackgroundKind,
    caller::{self, Turn},
    engine::{
        bootstrap::{Audience, TurnContext, TurnScope},
        AgentEngine,
    },
};

/// Direct operator turns on Home, general sessions and paired Telegram DMs run as `Turn::Main`.
/// Background sessions always get `Turn::Background`, and untrusted admissions or external
/// channels (`source == "channel"`) never receive `Turn::Main` authority (ADR 0064, 0013).
pub(super) fn resolve_turn(
    origin: AdmissionOrigin,
    background: Option<BackgroundKind>,
    conversation_source: Option<&str>,
) -> Turn {
    if background.is_some() || conversation_source == Some("background") {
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
            | AdmissionOrigin::GroupTask(_)
            | AdmissionOrigin::ChannelMessage(_),
            _,
        ) => Turn::Agent,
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
        ephemeral_context: &[Message],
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
        let main = self.agent_manager.get_main();
        let operator_chat_id = (turn == Turn::Main
            && speaks_for_user
            && (conversation_id == rushdino_common::models::DESKTOP_CONVERSATION_ID
                || crate::operator_chat::is_dm(&main.id, conversation_id)))
        .then_some(conversation_id);
        let request_id = match origin {
            AdmissionOrigin::ChannelMessage(receipt) => receipt.to_string(),
            _ => run_id.to_owned(),
        };
        excluded_ids.push(request_id.clone());
        let outside = source.as_deref() == Some("channel")
            || origin == AdmissionOrigin::TelegramCardSelection;
        let (mut prior_history, other_channel, space_binding) = tokio::try_join!(
            crate::engine::turn_pipeline::prepare_prior_history(
                &self.conversation,
                conversation_id,
                &model_key,
                &excluded_ids,
            ),
            crate::operator_chat::recent_context(&self.pool, &main.id, operator_chat_id),
            crate::mission_folders::SpaceBinding::resolve(
                &self.pool,
                mission_id,
                Some(conversation_id),
            ),
        )?;
        prior_history.extend(other_channel);
        let session_ctx = std::sync::Arc::new(match background {
            Some(kind) => self.background_tooling(kind),
            None => self.session_ctx.workspace(),
        });
        let desktop_turn = turn == Turn::Main
            && speaks_for_user
            && matches!(source.as_deref(), Some("desktop" | "session"));
        let system_message = TurnContext {
            bot: &main,
            tools: &session_ctx,
            scope: TurnScope {
                event: &format!("run:{run_id}"),
                policy_key: run_id,
                chat: conversation_id,
                mission: mission_id,
                space: &space_binding,
                receipt: matches!(origin, AdmissionOrigin::ChannelMessage(_))
                    .then_some(request_id.as_str()),
                audience: if outside {
                    Audience::Outside
                } else if desktop_turn {
                    Audience::DesktopMain
                } else if turn == Turn::Main {
                    Audience::Personal
                } else {
                    Audience::Team
                },
            },
            source: if outside {
                None
            } else if source.as_deref() == Some("agent")
                && crate::groups::wakes::group_of_conversation(conversation_id).is_some()
            {
                Some("group")
            } else {
                source.as_deref()
            },
            selected: selected_skills,
        }
        .prepare(&self.pool, self.pinned_instructions(), &mut prior_history)
        .await?;
        use crate::bot_identity::TurnService;
        if origin == AdmissionOrigin::DirectOperator
            && turn == Turn::Main
            && speaks_for_user
            && conversation_id == rushdino_common::models::DESKTOP_CONVERSATION_ID
            && crate::fresh_bootstrap::is_pending(&self.pool).await?
        {
            let mut bootstrap = Message::new(
                format!("bootstrap:{run_id}"),
                Role::User,
                crate::fresh_bootstrap::handoff_prompt(),
            );
            bootstrap.is_ephemeral = Some(true);
            prior_history.push(bootstrap);
        }
        let service = match source.as_deref() {
            Some("channel") => crate::channel_turn::channel_of_conversation(conversation_id)
                .map_or(TurnService::Internal, TurnService::Channel),
            Some(TELEGRAM_DM_SOURCE) if crate::operator_chat::is_dm(&main.id, conversation_id) => {
                TurnService::TelegramDm
            }
            Some("desktop" | "session") if origin == AdmissionOrigin::DirectOperator => {
                TurnService::Desktop
            }
            _ => TurnService::Internal,
        };
        let identity = service.resolve(&self.pool, &main.id).await?;
        if let Some(trace) = crate::tracing::scope::current() {
            crate::bot_identity::bind_turn(&trace, &main.id, &identity, &request_id).await;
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
        if !ephemeral_context.is_empty() {
            prior_history.extend(ephemeral_context.iter().cloned());
        }
        let user_msg_id = user_msg.id.clone();
        let (messages, opening_ids) = crate::engine::turn_pipeline::assemble_turn_messages(
            system_message,
            prior_history,
            user_msg,
        );
        Ok(PreparedTurn {
            messages,
            opening_ids,
            user_msg_id,
            session_ctx,
            space_binding,
            turn,
            desktop_turn,
            operator_chat_id: operator_chat_id.map(str::to_owned),
        })
    }
}
