//! The Space a turn works in, from its mission or its conversation.

use rushdino_common::Result;
use sqlx::SqlitePool;

/// The Space `mission` works in, if the server recorded one.
pub async fn space_for_mission(pool: &SqlitePool, mission: Option<&str>) -> Result<Option<String>> {
    let Some(mission) = mission.filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    let space: Option<Option<String>> =
        sqlx::query_scalar("SELECT space_id FROM space_bindings WHERE mission_id = ?1")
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
pub async fn set_space_for_mission(
    pool: &SqlitePool,
    mission: &str,
    space_id: Option<&str>,
) -> Result<()> {
    sqlx::query("UPDATE space_bindings SET space_id = ?1 WHERE mission_id = ?2")
        .bind(space_id.filter(|id| !id.is_empty()))
        .bind(mission)
        .execute(pool)
        .await?;
    Ok(())
}

#[cfg(test)]
#[path = "scope_tests.rs"]
mod tests;
