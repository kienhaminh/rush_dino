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

/// Management requires direct desktop admission.
pub fn ensure_operator_turn(ctx: &ToolExecutionContext) -> Result<()> {
    ensure_operator_turn_to(ctx, "create or update bots")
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

pub fn is_operator_turn(ctx: &ToolExecutionContext) -> bool {
    direct_desktop(ctx)
        && !ctx.actor_id.trim().is_empty()
        && ctx.turn == TurnAuthority::Operator
        && ctx.operator_chat_id.as_deref().is_none_or(|chat| {
            chat == crate::operator_chat::home_id(if ctx.actor_is_main {
                MAIN_BOT_SLUG
            } else {
                &ctx.actor_id
            })
        })
}

pub fn ensure_operator_turn_to(ctx: &ToolExecutionContext, action: &str) -> Result<()> {
    if !is_operator_turn(ctx) {
        return Err(AppError::forbidden(
            "operator_turn_required",
            format!("only a direct desktop request may {action}"),
        ));
    }
    Ok(())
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
    ensure_operator_turn_to(ctx, "administer teammates")?;
    let chat = ctx
        .operator_chat_id
        .as_deref()
        .or(ctx.conversation_id.as_deref());
    ctx.operator_messages
        .read()
        .ok()
        .and_then(|messages| messages.last().cloned())
        .filter(|m| {
            Some(m.conversation_id.as_str()) == chat
                && !indirect_request(&m.text)
                && ctx
                    .action_request
                    .as_deref()
                    .is_none_or(|text| text == m.text)
        })
        .ok_or_else(|| {
            AppError::forbidden(
                "direct_request_required",
                "A direct operator request is required",
            )
        })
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

/// Role changes use the same isolated operator evidence as bot administration.
pub async fn authorize_channel_change(ctx: &ToolExecutionContext, change: Value) -> Result<()> {
    review(
        ctx,
        "channel roles",
        include_str!("../../../../catalog/prompts/jobs/authorization/channel-role.md"),
        change,
    )
    .await
}

pub(crate) async fn authorize_artifacts(
    ctx: &ToolExecutionContext,
    paths: &[String],
    assignee: &str,
) -> Result<()> {
    review(
        ctx,
        "artifact editing",
        include_str!("../../../../catalog/prompts/jobs/authorization/artifact-edit.md"),
        json!({"paths":paths,"assignee":assignee}),
    )
    .await
}

const CREATION_PROMPT: &str =
    include_str!("../../../../catalog/prompts/jobs/authorization/bot-creation.md");

pub(super) async fn authorize_creation(
    ctx: &ToolExecutionContext,
    input: &PersistTeammateInput,
) -> Result<()> {
    let request = json!({"new_bot": {"slug": input.name, "name": input.display_name, "team_role": input.team_role, "description": input.description,
        "system_prompt": input.system_prompt, "skills": input.skills,
        "temperament": input.temperament, "icon": input.icon, "avatar": input.avatar, "color": input.color,
        "profile_id": input.profile_id, "model": input.model, "model_tier": input.model_tier,
        "effort": input.effort, "inbox_enabled": input.inbox_enabled}});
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
    ensure_operator_turn_to(ctx, "administer teammates")?;
    let (action, ids): (_, Vec<&str>) = match change {
        Change::Update(input) => ("update", vec![&input.name]),
        Change::Delete(ids) => ("delete", ids.iter().map(String::as_str).collect()),
        Change::Resume(id) => ("resume", vec![id]),
    };
    {
        for id in &ids {
            require_other_peer(ctx, id)?;
        }
    }
    let pool = manager
        .pool
        .as_deref()
        .ok_or_else(|| AppError::Agent("Bot roster unavailable".into()))?;
    let peers = PeerIdentity::roster(pool).await?;
    if !sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM bots WHERE id=?)")
        .bind(&ctx.actor_id)
        .fetch_one(pool)
        .await?
    {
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
        let mut changes = json!({"display_name": input.display_name, "team_role": input.team_role, "description": input.description,
            "system_prompt": input.system_prompt, "skills": input.skills,
            "icon": input.icon, "avatar": input.avatar, "color": input.color,
            "profile_id": input.profile_id, "model": input.model, "model_tier": input.model_tier,
            "effort": input.effort, "inbox_enabled": input.inbox_enabled});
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
