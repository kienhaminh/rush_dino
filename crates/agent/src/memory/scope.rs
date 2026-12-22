//! Which Memory scopes a turn recalls (docs/features/memory.md, One store).
//!
//! Every record has one scope: `general`, `project:<id>` or `bot:<id>`, where a `project:` id is a
//! Space id. A turn recalls General Memory, its own bot's, and its Space's when its mission is
//! pinned to a Space folder.

use rushdino_common::Result;
use sqlx::SqlitePool;

pub const GENERAL: &str = "general";

pub fn project_scope(id: &str) -> String {
    format!("project:{id}")
}

pub fn bot_scope(bot_id: &str) -> String {
    format!("bot:{bot_id}")
}

/// The scopes one turn may recall.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecallScopes {
    pub bot: Option<String>,
    pub project: Option<String>,
}

impl RecallScopes {
    /// The `memory_scope` values this turn recalls, General first.
    pub fn keys(&self) -> Vec<String> {
        let mut keys = vec![GENERAL.to_owned()];
        if let Some(project) = self.project.as_deref() {
            keys.push(project_scope(project));
        }
        if let Some(bot) = self.bot.as_deref() {
            keys.push(bot_scope(bot));
        }
        keys
    }

    /// The scopes of a turn by `actor` on `mission`: its project is the Space the server recorded
    /// when it pinned the mission. A lookup that fails recalls General and the bot only.
    pub async fn for_turn(pool: &SqlitePool, actor: &str, mission: Option<&str>) -> Self {
        let project = match project_for(pool, mission).await {
            Ok(project) => project,
            Err(error) => {
                tracing::warn!(%error, "could not read the mission's Space; recalling General Memory");
                None
            }
        };
        Self {
            bot: (!actor.trim().is_empty()).then(|| actor.to_owned()),
            project,
        }
    }
}

/// The Space `mission` works in, if the server recorded one.
pub async fn project_for(pool: &SqlitePool, mission: Option<&str>) -> Result<Option<String>> {
    let Some(mission) = mission.filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    let space: Option<Option<String>> =
        sqlx::query_scalar("SELECT space_id FROM mission_folders WHERE mission_id = ?1")
            .bind(mission)
            .fetch_optional(pool)
            .await?;
    if let Some(space) = space {
        return Ok(space.filter(|id| !id.is_empty()));
    }
    let space: Option<String> =
        sqlx::query_scalar("SELECT space_id FROM space_files WHERE mission_id = ?1 LIMIT 1")
            .bind(mission)
            .fetch_optional(pool)
            .await?;
    Ok(space.filter(|id| !id.is_empty()))
}

/// The Space `conversation_id` belongs to, covering `space_files`,
/// `routine:<msg_id>`, `inbox-<bot>@<root>`, and `subagent:*` conversations.
pub async fn space_for_conversation(
    pool: &SqlitePool,
    conversation_id: &str,
) -> Result<Option<String>> {
    rushdino_context::ViewerScope::space_for_conversation(pool, conversation_id).await
}

/// Records that `mission` works in the Space `space_id`. Only the server calls it, right after it
/// pins the mission to the Space folder; it changes nothing about the folder or the write fence.
pub async fn set_project(pool: &SqlitePool, mission: &str, space_id: Option<&str>) -> Result<()> {
    sqlx::query("UPDATE mission_folders SET space_id = ?1 WHERE mission_id = ?2")
        .bind(space_id.filter(|id| !id.is_empty()))
        .bind(mission)
        .execute(pool)
        .await?;
    Ok(())
}

/// `?n` placeholders for an `IN (...)` list of `count` values starting at `first`.
pub(crate) fn placeholders(first: usize, count: usize) -> String {
    (first..first + count)
        .map(|n| format!("?{n}"))
        .collect::<Vec<_>>()
        .join(",")
}

#[cfg(test)]
#[path = "scope_tests.rs"]
mod tests;
