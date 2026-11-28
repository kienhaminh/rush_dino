use rushdino_common::{AppError, Result};

use super::PreparedTurn;
use crate::{
    caller::{self, Turn},
    engine::{bootstrap::user_message, AgentEngine},
};

impl AgentEngine {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn prepare_assistant_turn(
        &self,
        run_id: &str,
        conversation_id: &str,
        user_input: &str,
        provider_name: &str,
        model: &str,
        selected_skills: &[crate::skill_manager::LoadedSkill],
        persist_user_message: bool,
        mission_id: Option<&str>,
    ) -> Result<PreparedTurn> {
        let background = self.background_kind(conversation_id).await?;
        let mut messages = self
            .conversation
            .context_messages_with_policy(
                conversation_id,
                &format!("{provider_name}/{model}"),
                false,
            )
            .await?;
        let steering_ids: Vec<String> =
            sqlx::query_scalar("SELECT message_id FROM run_steering WHERE run_id=?")
                .bind(run_id)
                .fetch_all(self.pool.as_ref())
                .await?;
        messages.retain(|message| !steering_ids.contains(&message.id));

        // 1 rolling breakpoint on the last persisted history message.
        if let Some(last) = messages.last_mut() {
            last.cache_breakpoint = Some(true);
        }

        let source: Option<String> =
            sqlx::query_scalar("SELECT source FROM conversations WHERE id=?")
                .bind(conversation_id)
                .fetch_optional(self.pool.as_ref())
                .await?;
        let system_message = self
            .build_conversation_system_prompt(
                conversation_id,
                selected_skills,
                background,
                source.as_deref(),
            )
            .await?;
        messages.insert(0, system_message);
        // Main only in the operator's own chats: a background session only reads (ADR 0064, 0013).
        let turn = match source.as_deref() {
            _ if background.is_some() => Turn::Background,
            Some("background") => Turn::Background,
            Some(_) => Turn::Main,
            _ => Turn::Agent,
        };

        let speaks_for_user = caller::agent_turn(user_input).is_none();
        let mut user_msg = user_message(user_input);
        let admitted_at = self.runtime.get_run(run_id).await?.created_at;
        user_msg.created_at = chrono::DateTime::parse_from_rfc3339(&admitted_at)
            .map_err(|error| AppError::Agent(format!("invalid run admission time: {error}")))?
            .with_timezone(&chrono::Utc);
        if persist_user_message {
            self.save_user_message_with_follow_up(
                conversation_id,
                &user_msg,
                user_input,
                background.is_none() && speaks_for_user,
            )
            .await?;
        } else {
            user_msg.is_ephemeral = Some(true);
        }
        let user_msg_id = user_msg.id.clone();
        // Memory loads passively: at most a pointer at the tail of the context,
        // just before the user's message, so the agent notices it and searches itself
        // (ADR 0051).
        messages.extend(self.recall_hint_message(user_input, mission_id).await);
        messages.push(user_msg);
        Ok(PreparedTurn {
            messages,
            user_msg_id,
            background,
            turn,
        })
    }
}
