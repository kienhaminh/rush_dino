use rushdino_common::{AppError, Result};

use super::{AdmissionOrigin, PreparedTurn};
use crate::{
    background_scope::BackgroundKind,
    caller::{self, Turn},
    engine::{bootstrap::user_message, AgentEngine},
};

/// Only direct operator turns on operator conversations (`desktop` or `session`) run as `Turn::Main`.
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
        (AdmissionOrigin::DirectOperator, Some("desktop" | "session")) => Turn::Main,
        (AdmissionOrigin::DirectOperator, _) => Turn::Agent,
        (AdmissionOrigin::Untrusted, _) => Turn::Agent,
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
        let (background, steering_ids, source, run_snapshot) = tokio::try_join!(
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
        let (prior_res, system_res, recall_hint) = tokio::join!(
            crate::engine::turn_pipeline::prepare_prior_history(
                &self.conversation,
                conversation_id,
                &model_key,
                &steering_ids,
            ),
            self.build_conversation_system_prompt(
                conversation_id,
                selected_skills,
                background,
                source.as_deref(),
            ),
            crate::engine::turn_pipeline::build_recall_hint(
                self.pool.as_ref(),
                "main",
                mission_id,
                user_input,
            ),
        );
        let prior_history = prior_res?;
        let system_message = system_res?;
        let turn = resolve_turn(origin, background, source.as_deref());

        let speaks_for_user = caller::agent_turn(user_input).is_none();
        let mut user_msg = user_message(user_input);
        user_msg.created_at = chrono::DateTime::parse_from_rfc3339(&run_snapshot.created_at)
            .map_err(|error| AppError::Agent(format!("invalid run admission time: {error}")))?
            .with_timezone(&chrono::Utc);
        if persist_user_message {
            self.save_user_message_with_follow_up(
                conversation_id,
                run_id,
                &user_msg,
                user_input,
                turn == Turn::Main && speaks_for_user,
            )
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
        })
    }
}
