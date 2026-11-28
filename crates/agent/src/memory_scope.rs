//! Which Memory scopes a turn recalls (docs/features/memory.md, One store).
//!
//! Every record has one scope: `general`, `project:<id>` or `bot:<id>`. A turn recalls General
//! Memory, its own bot's, and its project's when its mission is pinned to a Build project.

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

    /// The scopes of a turn by `actor` on `mission`: its project is the one the server recorded
    /// when it pinned the mission. A lookup that fails recalls General and the bot only.
    pub async fn for_turn(pool: &SqlitePool, actor: &str, mission: Option<&str>) -> Self {
        let project = match project_for(pool, mission).await {
            Ok(project) => project,
            Err(error) => {
                tracing::warn!(%error, "could not read the mission's project; recalling General Memory");
                None
            }
        };
        Self {
            bot: (!actor.trim().is_empty()).then(|| actor.to_owned()),
            project,
        }
    }

    /// The scopes of the running tool call's turn; General only outside a turn.
    pub async fn current(pool: &SqlitePool) -> Self {
        match crate::runtime_context::current_tool_execution_context() {
            Some(context) => {
                Self::for_turn(pool, &context.actor_id, context.mission_id.as_deref()).await
            }
            None => Self::default(),
        }
    }
}

/// The Build project `mission` works on, if the server recorded one.
pub async fn project_for(pool: &SqlitePool, mission: Option<&str>) -> Result<Option<String>> {
    let Some(mission) = mission.filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    let project: Option<Option<String>> =
        sqlx::query_scalar("SELECT build_project_id FROM mission_folders WHERE mission_id = ?1")
            .bind(mission)
            .fetch_optional(pool)
            .await?;
    Ok(project.flatten().filter(|id| !id.is_empty()))
}

/// Records that `mission` works on `build_project_id`. Only the server calls it, right after it pins
/// the mission to the project's folder; it changes nothing about the folder or the write fence.
pub async fn set_project(
    pool: &SqlitePool,
    mission: &str,
    build_project_id: Option<&str>,
) -> Result<()> {
    sqlx::query("UPDATE mission_folders SET build_project_id = ?1 WHERE mission_id = ?2")
        .bind(build_project_id.filter(|id| !id.is_empty()))
        .bind(mission)
        .execute(pool)
        .await?;
    Ok(())
}

/// Checks that `scope` is `general`, `project:<id>` or `bot:<id>`.
pub fn parse_scope(scope: &str) -> Result<&str> {
    let valid = scope == GENERAL
        || scope
            .strip_prefix("project:")
            .is_some_and(|id| !id.trim().is_empty() && !id.chars().any(char::is_control))
        || scope
            .strip_prefix("bot:")
            .is_some_and(|id| crate::agent_task_memory::AgentTaskMemory::validate_name(id).is_ok());
    if valid {
        Ok(scope)
    } else {
        Err(rushdino_common::AppError::Validation(format!(
            "scope must be general, project:<id> or bot:<id>, not {scope:?}"
        )))
    }
}

/// The active Memory records of one scope as Markdown, newest first, with a bot's seat notes
/// first under bot scope. Read-only: nothing ever reads it back.
pub async fn export_markdown(pool: &SqlitePool, scope: &str) -> Result<String> {
    use sqlx::Row;
    let scope = parse_scope(scope)?;
    let mut out = format!("# Memory: {scope}\n");
    if let Some(bot) = scope.strip_prefix("bot:") {
        let notes: Option<String> = sqlx::query_scalar(
            "SELECT text FROM bot_seat_notes WHERE bot_id = ?1 ORDER BY version DESC LIMIT 1",
        )
        .bind(bot)
        .fetch_optional(pool)
        .await?;
        if let Some(notes) = notes.filter(|text| !text.trim().is_empty()) {
            out.push_str(&format!("\n## Seat notes\n\n{}\n", notes.trim()));
        }
    }
    let rows = sqlx::query(
        "SELECT text, subject, attribute, evidence_json, updated_at FROM derived_records \
         WHERE memory_scope = ?1 AND kind = 'memory' AND status = 'active' \
         ORDER BY updated_at DESC, id",
    )
    .bind(scope)
    .fetch_all(pool)
    .await?;
    if !rows.is_empty() {
        out.push_str("\n## Records\n");
    }
    for row in rows {
        let evidence: Vec<String> =
            serde_json::from_str(&row.get::<String, _>("evidence_json")).unwrap_or_default();
        out.push_str(&format!(
            "\n- {}\n  - {} · {} · updated {}{}\n",
            row.get::<String, _>("text").trim().replace('\n', "\n  "),
            row.get::<String, _>("subject"),
            row.get::<String, _>("attribute"),
            row.get::<String, _>("updated_at"),
            if evidence.is_empty() {
                String::new()
            } else {
                format!(" · evidence: {}", evidence.join(", "))
            },
        ));
    }
    Ok(out)
}

/// `?n` placeholders for an `IN (...)` list of `count` values starting at `first`.
pub(crate) fn placeholders(first: usize, count: usize) -> String {
    (first..first + count)
        .map(|n| format!("?{n}"))
        .collect::<Vec<_>>()
        .join(",")
}

#[cfg(test)]
#[path = "memory_scope_tests.rs"]
mod tests;
