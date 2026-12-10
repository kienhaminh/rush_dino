//! What a bot's turn may do with Spaces: which Space it means when it names none, and whether
//! it may change files there. A background session or a turn started by an outside channel's
//! message only reads; a turn fenced to one Space folder (a file's team chat) changes files only
//! in that Space.

use std::path::{Path, PathBuf};

use rushdino_agent::{caller::Turn, channel_turn::channel_of_context, ToolContext};
use rushdino_common::{AppError, Result};

use super::SpaceStore;

impl SpaceStore {
    /// `space_id`, or for a fenced turn that names none, the Space it works in.
    pub(crate) async fn space_for_turn(
        &self,
        ctx: &ToolContext,
        space_id: Option<String>,
    ) -> Result<String> {
        match space_id {
            None if ctx.workspace_fenced => {
                let folder = ctx
                    .workspace_override
                    .as_deref()
                    .ok_or_else(|| AppError::Validation("this turn has no Space folder".into()))?;
                self.id_for_folder(folder).await
            }
            id => id
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AppError::Validation("space_id is required".into())),
        }
    }

    /// Refuses a change from a turn that only reads, and a change outside the Space folder a
    /// fenced turn is pinned to.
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
        if channel_of_context(ctx).is_some() {
            return Err(AppError::forbidden(
                "channel_turn_forbidden",
                "a turn from an outside channel cannot change Space files; ask the operator",
            ));
        }
        if !ctx.workspace_fenced {
            return Ok(());
        }
        let space = self.get(space_id).await?;
        let canonical = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let fenced = ctx.workspace_override.as_deref().map(canonical);
        if fenced.as_deref() != Some(canonical(&PathBuf::from(&space.path)).as_path()) {
            return Err(AppError::forbidden(
                "outside_turn_space",
                "this turn may change files only in the Space it works in",
            ));
        }
        Ok(())
    }
}
