//! My Space is unavailable to outside channels and server-folder missions.
use rushdino_agent::{caller::TurnAuthority, channel_turn::channel_of_context, ToolContext};
use rushdino_common::{AppError, Result};

use super::{Space, SpaceStore};

impl SpaceStore {
    pub(crate) async fn spaces_for_turn(&self, ctx: &ToolContext) -> Result<Vec<Space>> {
        check_access(ctx)?;
        self.list().await
    }

    pub(crate) async fn default_space_for_turn(&self, ctx: &ToolContext) -> Result<Space> {
        check_access(ctx)?;
        self.personal().await
    }

    pub(crate) async fn space_for_turn(
        &self,
        ctx: &ToolContext,
        space_id: Option<String>,
    ) -> Result<String> {
        check_access(ctx)?;
        if let Some(id) = space_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            super::require_personal(id)?;
        }
        Ok(super::PERSONAL_SPACE_ID.into())
    }

    pub(crate) async fn check_turn_may_read(
        &self,
        ctx: &ToolContext,
        space_id: &str,
    ) -> Result<()> {
        super::require_personal(space_id)?;
        check_access(ctx)?;
        if is_trigger_turn(ctx) {
            return Err(AppError::forbidden(
                "trigger_turn_space_forbidden",
                "a trigger-woken turn cannot read My Space",
            ));
        }
        Ok(())
    }

    pub(crate) async fn check_turn_may_change(
        &self,
        ctx: &ToolContext,
        space_id: &str,
    ) -> Result<()> {
        if ctx.turn == TurnAuthority::Background {
            return Err(AppError::forbidden(
                "background_turn_read_only",
                "a background session cannot change Space files",
            ));
        }
        super::require_personal(space_id)?;
        check_access(ctx)?;
        if is_trigger_turn(ctx) {
            return Err(AppError::forbidden(
                "trigger_turn_space_forbidden",
                "a trigger-woken turn cannot change My Space",
            ));
        }
        Ok(())
    }
}

fn is_trigger_sender(source: &str) -> bool {
    source
        .strip_prefix("trigger:")
        .is_some_and(|id| !id.is_empty())
}

fn is_trigger_conversation(conversation: &str) -> bool {
    let origin = match conversation.strip_prefix("inbox-") {
        Some(lane) => lane.split_once('@').map_or("", |(_, origin)| origin),
        None => conversation,
    };
    origin
        .strip_prefix("trigger-")
        .is_some_and(|id| !id.is_empty())
}

fn is_trigger_turn(ctx: &ToolContext) -> bool {
    ctx.source_reads
        .outside()
        .iter()
        .any(|s| is_trigger_sender(s))
        || ctx
            .conversation_id
            .as_deref()
            .is_some_and(is_trigger_conversation)
}

fn check_access(ctx: &ToolContext) -> Result<()> {
    if channel_of_context(ctx).is_some()
        || ctx.telegram_card_dm_id.is_some()
        || ctx.channel_receipt_id.is_some()
        || ctx.channel_group
    {
        return Err(AppError::forbidden(
            "channel_turn_forbidden",
            "a turn from an outside channel cannot use My Space",
        ));
    }
    match ctx.space_binding {
        rushdino_agent::SpaceBinding::LegacyPinnedFolder { .. } => {
            return Err(AppError::forbidden(
                "outside_turn_space",
                "server folders cannot access My Space",
            ));
        }
        rushdino_agent::SpaceBinding::DesktopSpace { .. } | rushdino_agent::SpaceBinding::None => {}
    }
    Ok(())
}
