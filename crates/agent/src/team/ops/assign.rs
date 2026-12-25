use rushdino_common::{models::Role, AppError, Result};
use uuid::Uuid;

use crate::{
    agent_manager::AgentManager,
    agent_message_store::{AgentMessageState, AgentMessageStore, SendMessageOptions},
    conversation::ConversationManager,
    engine::bootstrap::title_from,
};

use super::{
    validation::{normalize_agent_name, validate_model_tier},
    AssignWorkInput, AssignmentRecord, OPERATOR_ID,
};

/// Assign work to a named teammate. Persists an operator→agent inbox message
/// and a user message on that agent's conversation. Does not call an LLM.
pub async fn assign_work(
    manager: &AgentManager,
    messages: &AgentMessageStore,
    conversations: &ConversationManager,
    input: AssignWorkInput,
    profile_id: &str,
    model: &str,
    context: Option<&crate::runtime_context::ToolExecutionContext>,
) -> Result<AssignmentRecord> {
    assign_work_with_root(
        manager,
        messages,
        conversations,
        input,
        profile_id,
        model,
        context,
        AssignmentRoute::Inbox,
    )
    .await
}

pub(crate) enum AssignmentRoute<'a> {
    Inbox,
    Direct(&'a str),
    Retriable(&'a str),
    Board(&'a str),
}
#[allow(clippy::too_many_arguments)]
pub(crate) async fn assign_work_with_root(
    manager: &AgentManager,
    messages: &AgentMessageStore,
    conversations: &ConversationManager,
    input: AssignWorkInput,
    profile_id: &str,
    model: &str,
    context: Option<&crate::runtime_context::ToolExecutionContext>,
    route: AssignmentRoute<'_>,
) -> Result<AssignmentRecord> {
    let direct_root = match route {
        AssignmentRoute::Direct(root) => Some(root),
        _ => None,
    };
    let agent_id = normalize_agent_name(&input.agent_id);
    let message = input.message.trim();
    if message.is_empty() {
        return Err(AppError::Validation(
            "assignment message is required".to_owned(),
        ));
    }

    if profile_id.trim().is_empty() || model.trim().is_empty() {
        return Err(AppError::Validation(
            "assignment provider profile and model are required".into(),
        ));
    }
    let teammate = manager
        .get(&agent_id)
        .ok_or_else(|| AppError::Validation(format!("unknown agent: {agent_id}")))?;
    let agent_id = teammate.id.clone();
    if direct_root.is_some() && (teammate.is_main || !teammate.inbox_enabled) {
        return Err(AppError::Validation(
            "direct peer turn requires a peer with its inbox enabled".into(),
        ));
    }
    // The tier is the teammate's setting; a teammate pinned to a profile and model runs on the
    // pin, and one with no tier runs in normal mode (docs/features/models.md).
    let assignment_tier = if crate::model_choice::has_pinned_model(&teammate) {
        None
    } else {
        teammate
            .model_tier
            .as_deref()
            .map(validate_model_tier)
            .transpose()?
    };

    let (sender, mission_id, root_chat_conversation_id, root_run_id, hop_count) = if let Some(ctx) =
        context
    {
        let sender = ctx.actor_id.trim().to_owned();
        if sender.is_empty() {
            return Err(AppError::Validation(
                "assignment caller identity is required".into(),
            ));
        }
        if sender == agent_id {
            return Err(AppError::Validation(
                "agent cannot assign work to itself".into(),
            ));
        }
        let next_hop = if ctx
            .conversation_id
            .as_deref()
            .is_some_and(crate::agent_message_store::is_inbox_conversation)
        {
            ctx.hop_count.saturating_add(1)
        } else {
            ctx.hop_count
        };
        let mission_id = ctx.mission_id.clone().or_else(|| ctx.run_id.clone());
        let mission_exceeded = if next_hop >= crate::team_inbox::MAX_MISSION_HOPS {
            true
        } else if let Some(ref mission) = mission_id {
            messages.mission_hop_count(mission).await?
                >= i64::from(crate::team_inbox::MAX_MISSION_HOPS) * 3
        } else {
            false
        };
        if mission_exceeded && !teammate.is_main {
            return Err(AppError::Validation(format!(
                "assignment blocked to stop a runaway mission: exceeded maximum {} inter-agent hops",
                crate::team_inbox::MAX_MISSION_HOPS
            )));
        }
        if !manager.is_main(&sender) && !teammate.is_main {
            let since = (chrono::Utc::now() - chrono::Duration::minutes(10))
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            if messages.pair_streak(&sender, &agent_id, &since).await?
                >= crate::team_inbox::LOOP_LIMIT
            {
                return Err(AppError::Validation(format!(
                    "assignment blocked to stop a loop: {sender} and {agent_id} already traded {} consecutive messages",
                    crate::team_inbox::LOOP_LIMIT
                )));
            }
        }
        (
            sender,
            mission_id,
            ctx.root_chat
                .as_ref()
                .map(|r| r.conversation_id.clone())
                .or_else(|| ctx.conversation_id.clone()),
            ctx.root_run_id.clone().or_else(|| ctx.run_id.clone()),
            Some(next_hop),
        )
    } else if matches!(route, AssignmentRoute::Board(_)) {
        (
            crate::team_board::BOARD_SENDER.to_owned(),
            None,
            direct_root.map(str::to_owned),
            None,
            None,
        )
    } else {
        (
            OPERATOR_ID.to_owned(),
            None,
            direct_root.map(str::to_owned),
            None,
            None,
        )
    };

    let state = if teammate.inbox_enabled {
        AgentMessageState::Pending
    } else {
        AgentMessageState::Processed
    };
    let options = SendMessageOptions {
        from: sender.clone(),
        to: agent_id.clone(),
        content: message.to_owned(),
        state,
        assignment_tier,
        assignment_profile_id: Some(profile_id.to_owned()),
        // Normal mode: a teammate with its own model runs on it, else on the sender's model.
        assignment_model: Some(
            teammate
                .model
                .as_deref()
                .map(str::trim)
                .filter(|own| !own.is_empty())
                .unwrap_or(model)
                .to_owned(),
        ),
        mission_id,
        root_chat_conversation_id,
        root_run_id,
        hop_count,
        ..Default::default()
    };
    let agent_name = teammate.label();
    if let AssignmentRoute::Retriable(request_id) = route {
        let title = format!("{agent_name}: {}", title_from(message));
        return messages
            .send_operator_assignment_once(conversations, request_id, &agent_name, &title, options)
            .await;
    }
    let delivered = match route {
        AssignmentRoute::Board(task) => messages.send_board_task(task, options).await?,
        _ => messages.send_structured(options).await?,
    };

    let group_root = delivered.root_chat_conversation_id.as_deref().filter(|id| {
        matches!(route, AssignmentRoute::Board(_))
            && crate::groups::wakes::group_of_conversation(id).is_some()
    });
    let conversation_id = direct_root
        .or(group_root)
        .map(str::to_owned)
        .unwrap_or_else(|| agent_id.clone());
    if direct_root.is_none() && group_root.is_none() {
        let title = format!("{agent_name}: {}", title_from(message));
        conversations
            .create_agent_conversation_with_id(&conversation_id, &title)
            .await?;
        conversations
            .save_message(
                &conversation_id,
                &rushdino_common::models::Message::new(
                    Uuid::new_v4().to_string(),
                    Role::User,
                    message,
                ),
            )
            .await?;
    }

    Ok(AssignmentRecord {
        assignment_id: delivered.id,
        agent_id: teammate.id.clone(),
        agent_name,
        conversation_id,
        from: sender,
        to: agent_id,
        message: message.to_owned(),
    })
}
