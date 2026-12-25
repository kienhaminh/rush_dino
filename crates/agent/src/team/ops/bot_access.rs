//! Verify the originating operator message and the exact scope of a bot change.
use rushdino_common::{AppError, Result};
use serde_json::{json, Value};

use super::PersistTeammateInput;
use crate::{
    agent_manager::{AgentManager, PeerIdentity, MAIN_BOT_SLUG},
    caller::TurnAuthority,
    runtime_context::{OperatorMessage, ToolExecutionContext},
    tracing::Purpose,
};

/// Only Main in an operator desktop turn can change reporting lines or channel roles.
pub fn ensure_main_operator_turn(ctx: &ToolExecutionContext) -> Result<()> {
    ensure_main_operator_turn_to(ctx, "create or update bots")
}

// Quoted material and agent messages cannot authorize changes.
fn indirect_request(text: &str) -> bool {
    crate::caller::agent_turn(text).is_some()
        || text
            .lines()
            .all(|line| line.trim().is_empty() || line.trim_start().starts_with('>'))
}

/// Keep the management tools out of Telegram, even when a paired DM grants
/// an otherwise trusted Main turn. Discovery and dispatch use the same check.
fn direct_desktop(ctx: &ToolExecutionContext) -> bool {
    ctx.desktop_turn
        && ctx.delegation_depth == 0
        && ctx.hop_count == 0
        && ctx.root_chat.is_none()
        && ctx.root_run_id.is_none()
        && !ctx.is_workspace_fenced()
        && ctx.channel_receipt_id.is_none()
        && !ctx.channel_group
        && ctx.telegram_card_dm_id.is_none()
        && crate::channel_turn::channel_of_context(ctx).is_none()
        && !ctx
            .conversation_id
            .as_deref()
            .is_some_and(|id| id.starts_with("telegram-dm:"))
        && !ctx.action_request.as_deref().is_some_and(indirect_request)
}

pub fn is_main_operator_turn(ctx: &ToolExecutionContext) -> bool {
    direct_desktop(ctx)
        && ctx.is_main()
        && ctx.turn == TurnAuthority::Main
        && ctx
            .operator_chat_id
            .as_deref()
            .is_none_or(|chat| chat == rushdino_common::models::DESKTOP_CONVERSATION_ID)
}

pub fn ensure_main_operator_turn_to(ctx: &ToolExecutionContext, action: &str) -> Result<()> {
    if !is_main_operator_turn(ctx) {
        return Err(AppError::forbidden(
            "main_operator_turn_required",
            format!("only Main in a direct desktop conversation may {action}"),
        ));
    }
    Ok(())
}

pub(crate) fn is_peer_operator_turn(ctx: &ToolExecutionContext) -> bool {
    direct_desktop(ctx)
        && ctx.turn == TurnAuthority::Agent
        && !ctx.actor_id.is_empty()
        && !ctx.is_main()
        && ctx
            .operator_chat_id
            .as_deref()
            .is_some_and(|id| id == crate::operator_chat::home_id(&ctx.actor_id))
}

pub(super) fn require_other_peer(ctx: &ToolExecutionContext, target: &str) -> Result<()> {
    if target == MAIN_BOT_SLUG || target == ctx.actor_id {
        return Err(AppError::forbidden(
            "protected_bot",
            "Choose another teammate. Main and the acting bot are protected.",
        ));
    }
    Ok(())
}

pub(super) fn current_request(ctx: &ToolExecutionContext) -> Result<OperatorMessage> {
    let peer = is_peer_operator_turn(ctx);
    let chat = if peer {
        ctx.operator_chat_id.as_deref()
    } else {
        ensure_main_operator_turn_to(ctx, "administer teammates")?;
        ctx.conversation_id.as_deref()
    };
    ctx.operator_messages
        .read()
        .ok()
        .and_then(|messages| messages.last().cloned())
        .filter(|m| {
            Some(m.conversation_id.as_str()) == chat
                && !indirect_request(&m.text)
                && (!peer || Some(m.text.as_str()) == ctx.action_request.as_deref())
        })
        .ok_or_else(|| {
            if peer {
                AppError::forbidden(
                    "direct_request_required",
                    "A direct operator request is required",
                )
            } else {
                AppError::Validation("A current direct operator request is required".into())
            }
        })
}

fn check_peer_fields(input: &PersistTeammateInput) -> Result<()> {
    if input.profile_id.is_some()
        || input.model.is_some()
        || input.model_tier.is_some()
        || input.effort.is_some()
        || input.inbox_enabled.is_some()
    {
        return Err(AppError::forbidden(
            "main_operator_turn_required",
            "Only Main can configure model and inbox settings",
        ));
    }
    Ok(())
}

async fn review(
    ctx: &ToolExecutionContext,
    label: &str,
    prompt: &str,
    mut request: Value,
) -> Result<()> {
    let operator = current_request(ctx)?;
    request["operator_message"] = json!(operator.text);
    request["actor_id"] = json!(ctx.actor_id);
    crate::operator_intent::authorize(ctx, &operator, label, Purpose::BotAdmin, prompt, request)
        .await?;
    let latest = current_request(ctx)?;
    if latest.id != operator.id || latest.text != operator.text {
        return Err(AppError::Conflict(
            "The operator request changed during review. Check the latest message.".into(),
        ));
    }
    Ok(())
}

const CREATION_PROMPT: &str =
    include_str!("../../../../catalog/prompts/jobs/authorization/bot-creation.md");

pub(super) async fn authorize_peer_creation(
    ctx: &ToolExecutionContext,
    input: &PersistTeammateInput,
) -> Result<()> {
    check_peer_fields(input)?;
    let request = json!({"new_bot": {"slug": input.name, "name": input.display_name, "label": input.description,
        "rules": input.rules, "personality": input.system_prompt, "skills": input.skills, "claim_tags": input.claim_tags,
        "temperament": input.temperament, "icon": input.icon, "avatar": input.avatar, "color": input.color}});
    review(ctx, "bot creation", CREATION_PROMPT, request).await
}

const ADMIN_PROMPT: &str =
    include_str!("../../../../catalog/prompts/jobs/authorization/bot-admin.md");

pub(super) enum Change<'a> {
    Update(&'a PersistTeammateInput),
    Delete(&'a [String]),
    Resume(&'a str),
}

/// Return the exact roster to check again under the database write lock.
pub(super) async fn authorize_existing(
    ctx: &ToolExecutionContext,
    manager: &AgentManager,
    change: Change<'_>,
) -> Result<Vec<PeerIdentity>> {
    let peer = is_peer_operator_turn(ctx);
    if !peer || matches!(change, Change::Resume(_)) {
        ensure_main_operator_turn_to(ctx, "administer teammates")?;
    }
    let (action, ids): (_, Vec<&str>) = match change {
        Change::Update(input) => ("update", vec![&input.name]),
        Change::Delete(ids) => ("delete", ids.iter().map(String::as_str).collect()),
        Change::Resume(id) => ("resume", vec![id]),
    };
    if peer {
        for id in &ids {
            require_other_peer(ctx, id)?;
        }
    }
    let pool = manager
        .pool
        .as_deref()
        .ok_or_else(|| AppError::Agent("Bot roster unavailable".into()))?;
    let peers = PeerIdentity::roster(pool).await?;
    if peer && !peers.iter().any(|p| p.id == ctx.actor_id) {
        return Err(AppError::forbidden(
            "unknown_actor",
            "The acting bot is no longer on the team",
        ));
    }
    if ids.is_empty()
        || ids.iter().any(|id| !peers.iter().any(|p| p.id == *id))
        || ids.iter().collect::<std::collections::HashSet<_>>().len() != ids.len()
    {
        return Err(AppError::Validation(
            "Provide distinct, exact peer IDs from manage_bots list. Main is protected.".into(),
        ));
    }
    let mut proposal = json!({"action": action, "agent_ids": ids});
    if let Change::Update(input) = change {
        check_peer_fields(input)?;
        let mut changes = json!({"display_name": input.display_name, "description": input.description,
            "rules": input.rules, "system_prompt": input.system_prompt, "skills": input.skills,
            "claim_tags": input.claim_tags, "icon": input.icon, "avatar": input.avatar, "color": input.color});
        let fields = changes
            .as_object_mut()
            .expect("profile changes are an object");
        fields.retain(|_, value| !value.is_null());
        if fields.is_empty() || input.temperament.is_some() {
            return Err(AppError::Validation(
                "Provide profile changes and omit the permanent temperament.".into(),
            ));
        }
        proposal["changes"] = changes;
    }
    review(
        ctx,
        "bot administration",
        ADMIN_PROMPT,
        json!({"peers":peers,"proposed_action":proposal}),
    )
    .await?;
    Ok(peers)
}
