//! Identity of a RushDino bot lifetime and of the request currently being handled.

use rushdino_common::{
    bot_service_identity::{self, BotServiceIdentity},
    Result,
};
use sqlx::SqlitePool;

/// Resolves a bot's display slug from SQLite, falling back to `bot_id`.
pub(crate) async fn bot_slug(pool: Option<&SqlitePool>, bot_id: &str) -> String {
    if let Some(pool) = pool {
        if let Ok(Some(slug)) = sqlx::query_scalar::<_, String>(
            "SELECT slug FROM bots WHERE id = ?1 AND COALESCE(slug, '') <> '' LIMIT 1",
        )
        .bind(bot_id)
        .fetch_optional(pool)
        .await
        {
            return slug;
        }
    }
    bot_id.to_owned()
}

/// The service through which this turn arrived, supplied by the runtime.
pub(crate) enum TurnService<'a> {
    Desktop,
    TelegramDm,
    Channel(&'a str),
    Internal,
}

impl TurnService<'_> {
    pub(crate) async fn resolve(self, pool: &SqlitePool, bot: &str) -> Result<BotServiceIdentity> {
        let platform;
        let key = match self {
            Self::Desktop => "desktop",
            Self::TelegramDm => "telegram",
            Self::Internal => "rushdino",
            Self::Channel(id) => {
                platform =
                    sqlx::query_scalar::<_, String>("SELECT platform FROM channels WHERE id=?")
                        .bind(id)
                        .fetch_optional(pool)
                        .await?;
                platform.as_deref().unwrap_or("rushdino")
            }
        };
        bot_service_identity::resolve(pool, bot, key).await
    }
}

pub(crate) async fn bind_turn(
    trace: &crate::tracing::TraceContext,
    bot: &str,
    identity: &BotServiceIdentity,
    request_id: &str,
) {
    trace.bind_bot_account(bot, &identity.account_id);
    trace.set_attribute("requestId", request_id.into());
    if let Err(error) =
        bot_service_identity::record_trace(trace.store.pool(), &trace.trace_id, identity).await
    {
        tracing::warn!(%error, "could not record turn service identity");
    }
}

#[cfg(test)]
#[path = "bot_identity_tests.rs"]
mod tests;
