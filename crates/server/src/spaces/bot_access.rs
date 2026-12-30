use super::{Space, SpaceStore};
use crate::linked_files::check_access;
use rushdino_agent::ToolContext;
use rushdino_common::Result;

impl SpaceStore {
    pub(crate) async fn spaces_for_turn(&self, ctx: &ToolContext) -> Result<Vec<Space>> {
        check_access(ctx)?;
        self.list().await
    }

    pub(crate) async fn default_space_for_turn(&self, ctx: &ToolContext) -> Result<Space> {
        check_access(ctx)?;
        self.personal().await
    }
}
