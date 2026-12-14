//! Stable storage keys for bots. Slugs are selectors only at user-facing boundaries.
use crate::{AppError, Result};
use sqlx::SqlitePool;

pub const MAIN_PERSONALITY: &str = include_str!("../../catalog/prompts/chat/main-personality.md");
pub const MAIN_RULES: &str = include_str!("../../catalog/prompts/chat/main-rules.md");

pub async fn main_id(pool: &SqlitePool) -> Result<String> {
    sqlx::query_scalar("SELECT id FROM bots WHERE is_main = 1")
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AppError::NotFound("primary bot".into()))
}

/// UUID selectors can never fall through to a new bot's slug.
pub async fn resolve(pool: &SqlitePool, selector: &str) -> Result<String> {
    let selector = selector.trim();
    let sql = if uuid::Uuid::try_parse(selector).is_ok() {
        "SELECT id FROM bots WHERE id=? COLLATE NOCASE"
    } else {
        "SELECT id FROM bots WHERE slug=? COLLATE NOCASE"
    };
    sqlx::query_scalar(sql)
        .bind(selector)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("unknown bot: {selector}")))
}
