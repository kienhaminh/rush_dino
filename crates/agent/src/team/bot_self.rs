//! A bot's own working rules and seat notes, as the bot reads and changes them itself: never in
//! a background session, and only read in a turn from an outside channel.

use std::sync::Arc;

use sqlx::SqlitePool;

use rushdino_common::{AppError, Result};

use crate::{
    agent_manager::AgentManager, agent_task_memory::AgentTaskMemory, caller::TurnAuthority,
    tool_contract::ToolContext,
};

const SELF_NOTES_MAX_CHARS: usize = 8000;
const SELF_RULES_MAX_CHARS: usize = 4000;
const INJECTED_SELF_RULES_MAX_CHARS: usize = 1200;

pub(crate) async fn injected_self_rules(pool: &SqlitePool, bot_id: &str) -> Result<Option<String>> {
    let raw = sqlx::query_scalar::<_, String>("SELECT text FROM bot_self_rules WHERE bot_id = ?1")
        .bind(bot_id)
        .fetch_optional(pool)
        .await?;
    let Some(raw) = raw else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() <= INJECTED_SELF_RULES_MAX_CHARS {
        return Ok(Some(trimmed.to_owned()));
    }
    let clipped: String = trimmed
        .chars()
        .take(INJECTED_SELF_RULES_MAX_CHARS)
        .collect();
    Ok(Some(format!("{clipped}…")))
}

pub(crate) struct BotSelf {
    pool: Arc<SqlitePool>,
    agent_manager: Arc<AgentManager>,
}

pub(crate) struct SelfView {
    pub bot_id: String,
    pub rules: String,
    pub self_rules: String,
    pub self_notes: String,
}

impl BotSelf {
    pub(crate) fn new(pool: Arc<SqlitePool>, agent_manager: Arc<AgentManager>) -> Self {
        Self {
            pool,
            agent_manager,
        }
    }

    pub(crate) async fn read(&self, ctx: &ToolContext) -> Result<SelfView> {
        refuse_background(ctx)?;
        let bot_id = ctx.actor_or_main().to_owned();
        let rules = self
            .agent_manager
            .get(&bot_id)
            .and_then(|bot| bot.rules)
            .unwrap_or_default();
        let self_notes = AgentTaskMemory::new(self.pool.clone())
            .current_seat_note(&bot_id)
            .await?
            .map(|note| note.text)
            .unwrap_or_default();
        let self_rules =
            sqlx::query_scalar::<_, String>("SELECT text FROM bot_self_rules WHERE bot_id = ?1")
                .bind(&bot_id)
                .fetch_optional(self.pool.as_ref())
                .await?
                .unwrap_or_default();
        Ok(SelfView {
            bot_id,
            rules,
            self_rules,
            self_notes,
        })
    }

    /// Saves `content` as the bot's newest seat notes; returns the bot and the new version.
    pub(crate) async fn update_notes(
        &self,
        ctx: &ToolContext,
        content: Option<String>,
    ) -> Result<(String, i64)> {
        let (bot_id, content) = changeable(
            ctx,
            content,
            "update_self_notes",
            SELF_NOTES_MAX_CHARS,
            "self notes",
        )?;
        let saved = AgentTaskMemory::new(self.pool.clone())
            .save_bot_memory(&bot_id, &content, "self")
            .await?;
        Ok((bot_id, saved.version))
    }

    /// Replaces the bot's working rules with `content`; returns the bot.
    pub(crate) async fn update_rules(
        &self,
        ctx: &ToolContext,
        content: Option<String>,
    ) -> Result<String> {
        let (bot_id, content) = changeable(
            ctx,
            content,
            "update_self_rules",
            SELF_RULES_MAX_CHARS,
            "self rules",
        )?;
        sqlx::query("INSERT INTO bot_self_rules (bot_id, text, updated_at) VALUES (?1, ?2, ?3) \
                     ON CONFLICT(bot_id) DO UPDATE SET text=excluded.text, updated_at=excluded.updated_at")
            .bind(&bot_id)
            .bind(&content)
            .bind(chrono::Utc::now().to_rfc3339())
            .execute(self.pool.as_ref())
            .await?;
        Ok(bot_id)
    }
}

fn refuse_background(ctx: &ToolContext) -> Result<()> {
    if ctx.turn == TurnAuthority::Background {
        return Err(AppError::forbidden(
            "background_turn_read_only",
            "a background session cannot read or update bot self-management state",
        ));
    }
    Ok(())
}

/// The bot and its trimmed new text, when this turn may change its own state.
fn changeable(
    ctx: &ToolContext,
    content: Option<String>,
    action: &str,
    max_chars: usize,
    what: &str,
) -> Result<(String, String)> {
    refuse_background(ctx)?;
    if crate::channel_turn::channel_of_context(ctx).is_some() {
        return Err(AppError::forbidden(
            "channel_turn_forbidden",
            "a turn from an outside channel cannot change the bot's rules or seat notes",
        ));
    }
    let content =
        content.ok_or_else(|| AppError::Validation(format!("content is required for {action}")))?;
    let trimmed = content.trim();
    if trimmed.chars().count() > max_chars {
        return Err(AppError::Validation(format!(
            "{what} must be {max_chars} characters or fewer"
        )));
    }
    Ok((ctx.actor_or_main().to_owned(), trimmed.to_owned()))
}
