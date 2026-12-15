//! My Space is unavailable to outside channels and server-folder missions.
use rushdino_agent::{caller::Turn, channel_turn::channel_of_context, ToolContext};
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

    pub(crate) async fn check_turn_may_change(
        &self,
        ctx: &ToolContext,
        space_id: &str,
    ) -> Result<()> {
        if ctx.turn == Turn::Background {
            return Err(AppError::forbidden(
                "background_turn_read_only",
                "a background session cannot change Space files",
            ));
        }
        super::require_personal(space_id)?;
        check_access(ctx)
    }
}

fn check_access(ctx: &ToolContext) -> Result<()> {
    if channel_of_context(ctx).is_some() {
        return Err(AppError::forbidden(
            "channel_turn_forbidden",
            "a turn from an outside channel cannot use My Space",
        ));
    }
    if ctx.workspace_fenced {
        return Err(AppError::forbidden(
            "outside_turn_space",
            "server folders cannot access My Space",
        ));
    }
    Ok(())
}
