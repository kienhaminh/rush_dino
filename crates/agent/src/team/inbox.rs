//! Inter-agent messaging: send structured messages to teammates, or check inbox.
//! The sender is always the running tool execution context's agent.

use std::sync::Arc;

use serde::Serialize;

use rushdino_common::{AppError, Result};

use crate::{
    agent_manager::AgentManager,
    agent_message_store::{AgentMessage, AgentMessageState, AgentMessageStore, SendMessageOptions},
    caller::TurnAuthority,
    runtime_context::ToolExecutionContext,
};

/// New messages two agents may trade alone within `LOOP_WINDOW_MINUTES`
/// before further ones are held. Their replies don't count; the
/// operator or another agent joining in starts a new streak.
pub(crate) const LOOP_LIMIT: i64 = 8;
const LOOP_WINDOW_MINUTES: i64 = 10;

/// Maximum inter-agent hops within one mission in a message chain.
pub const MAX_MISSION_HOPS: u8 = 20;

/// Serializes the loop and mission checks with the insert they guard. A bot can call
/// `message_bot` several times in one response and those calls run in parallel; without this
/// each would count the streak before any of the others was stored, and all would pass.
static SEND_GUARD: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Debug, Clone, Default)]
pub struct SendAgentMessageInput {
    pub to: String,
    pub content: String,
    pub artifact_refs: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendAgentMessageResult {
    pub message: AgentMessage,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<String>,
}

pub struct TeamInbox {
    store: Arc<AgentMessageStore>,
    agent_manager: Arc<AgentManager>,
}

impl TeamInbox {
    pub fn new(store: Arc<AgentMessageStore>, agent_manager: Arc<AgentManager>) -> Self {
        Self {
            store,
            agent_manager,
        }
    }

    pub async fn send_message(
        &self,
        context: &ToolExecutionContext,
        input: SendAgentMessageInput,
    ) -> Result<SendAgentMessageResult> {
        if context.turn == TurnAuthority::Background {
            return Err(AppError::Validation(
                "background sessions cannot send team messages".into(),
            ));
        }
        let from = context.actor_id.as_str();
        if from.is_empty() || self.agent_manager.get_by_id(from).is_none() {
            return Err(AppError::Validation(
                "agent messaging requires a known runtime identity".into(),
            ));
        }

        let to = input.to.trim();
        if to.is_empty() {
            return Err(AppError::Validation("to is required".to_owned()));
        }
        let recipient = self
            .agent_manager
            .resolve(to)
            .map_err(|_| AppError::Validation(format!("unknown agent: {to}")))?;
        let to = recipient.as_str();
        if to == from {
            return Err(AppError::Validation("cannot message yourself".to_owned()));
        }
        let content = input.content.trim();
        if content.is_empty() {
            return Err(AppError::Validation("content must not be empty".into()));
        }

        let target = self
            .agent_manager
            .get_by_id(to)
            .ok_or_else(|| AppError::Validation(format!("unknown agent: {to}")))?;
        // The tier is the target bot's setting, never the sender's choice; a bot pinned to a
        // profile and model runs on that pin instead (docs/features/models.md).
        let target_tier = target
            .model_tier
            .as_deref()
            .filter(|_| !crate::model_choice::has_pinned_model(&target))
            .and_then(rushdino_providers::ModelTier::parse);
        let (assignment_tier, assignment_profile_id, assignment_model) =
            match self.resolve_run_profile(context.run_id.as_deref()).await {
                Some((profile_id, model)) => (
                    target_tier.map(|tier| tier.as_str().to_owned()),
                    Some(profile_id),
                    Some(model),
                ),
                None => (None, None, None),
            };
        let initial_state = if target.inbox_enabled {
            AgentMessageState::Pending
        } else {
            AgentMessageState::Processed
        };
        let next_hop = if context
            .conversation_id
            .as_deref()
            .is_some_and(crate::agent_message_store::is_inbox_conversation)
        {
            context.hop_count.saturating_add(1)
        } else {
            context.hop_count
        };
        let mission_id = context
            .mission_id
            .clone()
            .or_else(|| context.run_id.clone());
        let _send_guard = SEND_GUARD.lock().await;
        let mission_message_limit = i64::from(MAX_MISSION_HOPS) * 3;
        let mission_exceeded = if next_hop >= MAX_MISSION_HOPS {
            Some(format!(
                "Held to stop a runaway conversation: exceeded maximum {MAX_MISSION_HOPS} inter-agent hops."
            ))
        } else if let Some(ref mission) = mission_id {
            (self.store.mission_hop_count(mission).await? >= mission_message_limit).then(|| {
                format!(
                    "Held to stop a runaway conversation: it reached {mission_message_limit} team messages."
                )
            })
        } else {
            None
        };
        // A direct operator request can reopen a stalled exchange with any bot.
        // The mission budget still applies to every sender.
        let looping = initial_state == AgentMessageState::Pending
            && context.turn != TurnAuthority::Operator
            && {
                let since = (chrono::Utc::now() - chrono::Duration::minutes(LOOP_WINDOW_MINUTES))
                    .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
                self.store.pair_streak(from, to, &since).await? >= LOOP_LIMIT
            };
        let reason = if looping {
            let hint = "Your answer to an inbox message goes back to its sender automatically.";
            Some(format!("Not delivered to stop a loop: {from} and {to} traded {LOOP_LIMIT} messages with no one else involved. {hint}"))
        } else {
            mission_exceeded
        };
        if let Some(reason) = reason {
            let held = self
                .store
                .send_structured(
                    SendMessageOptions {
                        from: from.to_owned(),
                        to: to.to_owned(),
                        content: content.to_owned(),
                        state: AgentMessageState::Failed,
                        kind: Some("message".into()),
                        artifact_refs: input.artifact_refs,
                        ..Default::default()
                    }
                    .with_execution_context(context),
                )
                .await?;
            self.store.mark_failed(&held.id, &reason).await?;
            return Ok(SendAgentMessageResult {
                message: held,
                status: "held",
                blocked_reason: Some(reason),
            });
        }

        let options = SendMessageOptions {
            from: from.to_owned(),
            to: to.to_owned(),
            content: content.to_owned(),
            state: initial_state,
            assignment_tier,
            assignment_profile_id,
            assignment_model,
            kind: Some("message".into()),
            artifact_refs: input.artifact_refs,
            ..Default::default()
        }
        .with_execution_context(context);
        let msg = self.store.send_structured(options).await?;

        let status = if initial_state == AgentMessageState::Pending {
            "queued"
        } else {
            "sent"
        };
        Ok(SendAgentMessageResult {
            message: msg,
            status,
            blocked_reason: None,
        })
    }

    async fn resolve_run_profile(&self, run_id: Option<&str>) -> Option<(String, String)> {
        let run_id = run_id?;
        let row = sqlx::query_as::<_, (Option<String>, String)>(
            "SELECT fallback_profile_id, model FROM runtime_runs WHERE id=? AND state='running'",
        )
        .bind(run_id)
        .fetch_optional(self.store.pool().as_ref())
        .await
        .ok()??;
        let profile_id = row.0.filter(|id| !id.is_empty())?;
        Some((profile_id, row.1))
    }

    /// Only the bot executing the memory tool may read its own inbox.
    pub async fn check(&self, context: &ToolExecutionContext) -> Result<String> {
        if context.turn == TurnAuthority::Background {
            return Err(AppError::Validation(
                "a background session only reads; it has no inbox".to_owned(),
            ));
        }
        let from = context.actor();
        if from.is_empty() || self.agent_manager.get_by_id(from).is_none() {
            return Err(AppError::Validation(
                "checking the inbox requires a known runtime identity".into(),
            ));
        }
        let messages = self.store.inbox(from, true).await?;
        if messages.is_empty() {
            return Ok("No unread messages.".to_owned());
        }

        for msg in &messages {
            self.store.mark_read(&msg.id).await?;
        }

        let mut output = format!("{} unread message(s):\n\n", messages.len());
        for msg in &messages {
            output.push_str(&format!(
                "From: {}\nTime: {}\nState: {}\n{}\n---\n",
                msg.from_agent,
                msg.created_at,
                msg.state.as_str(),
                msg.content
            ));
        }
        Ok(output)
    }
}
