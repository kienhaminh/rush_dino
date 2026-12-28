//! Desktop's direct-message endpoint keeps its receipt shape while admitting a normal run.
use std::sync::Arc;

use rushdino_common::{digest::sha256_null_delimited, AppError, Result};

use super::{normalize_agent_name, DirectMessageInput, DirectMessageReceipt, OPERATOR_ID};
use crate::{AgentEngine, AtomicRunAdmission, RunStart};

impl AgentEngine {
    pub async fn send_direct_message_once(
        self: &Arc<Self>,
        input: DirectMessageInput,
        request_id: &str,
    ) -> Result<DirectMessageReceipt> {
        let message = input.message.trim();
        if request_id.trim().is_empty() || request_id.len() > 256 || message.is_empty() {
            return Err(AppError::Validation(
                "Direct messages require text and a valid requestId".into(),
            ));
        }
        let bot = self
            .agent_manager
            .get(&normalize_agent_name(&input.agent_id))
            .ok_or_else(|| AppError::NotFound("Direct chat bot unavailable".into()))?;
        // A retry may refer to a receipt committed before the direct-chat migration.
        if let Some(record) = self
            .message_store
            .operator_message_receipt(request_id, &bot.id, message)
            .await?
        {
            return Ok(record);
        }
        let (conversation_id, source) = if bot.is_main {
            ("desktop".to_owned(), "desktop")
        } else {
            (crate::operator_chat::home_id(&bot.id), "desktop_peer")
        };
        self.conversation
            .create_user_conversation_with_id(&conversation_id, &bot.label(), "local", source)
            .await?;
        let admission = self
            .start_run_with_receipt(
                None,
                RunStart {
                    session_id: &conversation_id,
                    conversation_id: &conversation_id,
                    message,
                    overrides: Default::default(),
                },
                "desktop-direct",
                request_id,
                &sha256_null_delimited(&[&bot.id, message]),
            )
            .await?;
        let receipt = match admission {
            AtomicRunAdmission::Accepted(value) | AtomicRunAdmission::Replayed(Some(value)) => {
                value
            }
            AtomicRunAdmission::Replayed(None) => {
                return Err(AppError::Conflict("Run receipt expired".into()))
            }
        };
        let message_id = receipt["run"]["id"]
            .as_str()
            .ok_or_else(|| AppError::Agent("Missing direct run ID".into()))?
            .to_owned();
        Ok(DirectMessageReceipt {
            message_id,
            agent_id: bot.id.clone(),
            agent_name: bot.label(),
            conversation_id,
            from: OPERATOR_ID.into(),
            to: bot.id,
            message: message.to_owned(),
        })
    }
}
