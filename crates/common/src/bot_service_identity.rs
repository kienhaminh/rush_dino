//! Durable pseudonymous identities for a bot account's use of a service.

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

use crate::{AppError, Result};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotServiceIdentity {
    pub account_id: String,
    pub service_key: String,
    pub service_identity_id: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BotAccountServices {
    pub account_id: String,
    pub items: Vec<BotServiceIdentity>,
}

/// Discover identities for the current account, even when it has yet to use a service.
pub async fn list_for_bot(pool: &SqlitePool, bot_id: &str) -> Result<BotAccountServices> {
    let rows: Vec<(String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT b.account_id, i.service_key, i.service_identity_id FROM bots b
         LEFT JOIN bot_service_identities i ON i.account_id=b.account_id
         WHERE b.id=? ORDER BY i.service_key",
    )
    .bind(bot_id)
    .fetch_all(pool)
    .await?;
    let account_id = rows
        .first()
        .map(|row| row.0.clone())
        .ok_or_else(|| AppError::NotFound(format!("bot {bot_id}")))?;
    let items = rows
        .into_iter()
        .filter_map(|(account_id, key, id)| {
            Some(BotServiceIdentity {
                account_id,
                service_key: key?,
                service_identity_id: id?,
            })
        })
        .collect();
    Ok(BotAccountServices { account_id, items })
}

/// Resolve against a trusted account ID captured before asynchronous work began.
/// This also works after the bot is deleted, preserving attribution to that lifetime.
pub async fn resolve_for_account(
    pool: &SqlitePool,
    account_id: &str,
    service_key: &str,
) -> Result<BotServiceIdentity> {
    if account_id.is_empty() || service_key.is_empty() {
        return Err(AppError::Validation(
            "account ID and service key must not be empty".into(),
        ));
    }
    if let Some(service_identity_id) = sqlx::query_scalar(
        "SELECT service_identity_id FROM bot_service_identities WHERE account_id = ?1 AND service_key = ?2",
    )
    .bind(account_id)
    .bind(service_key)
    .fetch_optional(pool)
    .await?
    {
        return Ok(BotServiceIdentity {
            account_id: account_id.to_owned(),
            service_key: service_key.to_owned(),
            service_identity_id,
        });
    }
    let row: Option<(String, String, String)> = sqlx::query_as(
        "INSERT INTO bot_service_identities (account_id, service_key) SELECT ?1, ?2 \
         WHERE EXISTS (SELECT 1 FROM bots WHERE account_id = ?1) OR \
         EXISTS (SELECT 1 FROM bot_service_identities WHERE account_id = ?1) \
         ON CONFLICT(account_id, service_key) DO UPDATE SET service_key = excluded.service_key \
         RETURNING account_id, service_key, service_identity_id",
    )
    .bind(account_id)
    .bind(service_key)
    .fetch_optional(pool)
    .await?;
    let (account_id, service_key, service_identity_id) =
        row.ok_or_else(|| AppError::NotFound(format!("bot account {account_id}")))?;
    Ok(BotServiceIdentity {
        account_id,
        service_key,
        service_identity_id,
    })
}

/// Resolve a service identity atomically against the current bot lifetime.
pub async fn resolve(
    pool: &SqlitePool,
    bot_id: &str,
    service_key: &str,
) -> Result<BotServiceIdentity> {
    if service_key.is_empty() {
        return Err(AppError::Validation("service key must not be empty".into()));
    }
    let existing: Option<(String, String)> = sqlx::query_as(
        "SELECT i.account_id, i.service_identity_id FROM bots b JOIN bot_service_identities i \
         ON i.account_id = b.account_id WHERE b.id = ?1 AND i.service_key = ?2",
    )
    .bind(bot_id)
    .bind(service_key)
    .fetch_optional(pool)
    .await?;
    if let Some((account_id, service_identity_id)) = existing {
        return Ok(BotServiceIdentity {
            account_id,
            service_key: service_key.to_owned(),
            service_identity_id,
        });
    }
    let row: Option<(String, String, String)> = sqlx::query_as(
        "INSERT INTO bot_service_identities (account_id, service_key) \
         SELECT account_id, ?2 FROM bots WHERE id = ?1 \
         ON CONFLICT(account_id, service_key) DO UPDATE SET service_key = excluded.service_key \
         RETURNING account_id, service_key, service_identity_id",
    )
    .bind(bot_id)
    .bind(service_key)
    .fetch_optional(pool)
    .await?;
    let (account_id, service_key, service_identity_id) =
        row.ok_or_else(|| AppError::NotFound(format!("bot {bot_id}")))?;
    Ok(BotServiceIdentity {
        account_id,
        service_key,
        service_identity_id,
    })
}

/// Associate a trace with an already-resolved identity, including after bot deletion.
pub async fn record_trace(
    pool: &SqlitePool,
    trace_id: &str,
    identity: &BotServiceIdentity,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO trace_bot_services (trace_id, account_id, service_key, service_identity_id) \
         VALUES (?1, ?2, ?3, ?4) ON CONFLICT(trace_id, service_identity_id) DO UPDATE SET \
         account_id = excluded.account_id, service_key = excluded.service_key \
         WHERE account_id != excluded.account_id OR service_key != excluded.service_key",
    )
    .bind(trace_id)
    .bind(&identity.account_id)
    .bind(&identity.service_key)
    .bind(&identity.service_identity_id)
    .execute(pool)
    .await?;
    Ok(())
}

#[cfg(test)]
#[path = "bot_service_identity_tests.rs"]
mod tests;
