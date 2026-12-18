//! What the sandbox lets a bot do beyond its turn's folders and the hosts every bot reaches:
//! folders its commands may write and hosts they may reach (sandbox plan GĐ2), and connector
//! actions it may run without the operator being asked again. Every grant and removal goes in
//! the security log.
use serde::Serialize;
use sqlx::SqlitePool;

use crate::{
    security_log::{self, ActorKind, NewEvent},
    Result,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantKind {
    /// A folder (or file) the bot's commands may write.
    Path,
    /// A host (`api.example.com`, or `*.example.com` for its subdomains) they may reach.
    Host,
    /// A connector action (`<server>__<tool>`) the operator always allows for the bot when the
    /// action reviewer is unsure. The reviewer still checks every call.
    Connector,
}

impl GrantKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Path => "path",
            Self::Host => "host",
            Self::Connector => "connector",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "path" => Some(Self::Path),
            "host" => Some(Self::Host),
            "connector" => Some(Self::Connector),
            _ => None,
        }
    }
}

/// Who gave a grant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantedBy {
    /// The boundary reviewer, on the bot's request.
    Reviewer,
    /// The operator, on a card or from Settings.
    Operator,
    /// Reached while the egress proxy only recorded.
    Learned,
}

impl GrantedBy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reviewer => "reviewer",
            Self::Operator => "operator",
            Self::Learned => "learned",
        }
    }
}

/// One row of `sandbox_grants`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Grant {
    pub bot_id: String,
    pub kind: String,
    pub value: String,
    pub granted_by: String,
    pub reason: String,
    pub created_at: String,
    pub last_used_at: Option<String>,
}

/// The values of `bot`'s grants of `kind`.
pub async fn values(pool: &SqlitePool, bot: &str, kind: GrantKind) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT value FROM sandbox_grants WHERE bot_id = ?1 AND kind = ?2 ORDER BY value",
    )
    .bind(bot)
    .bind(kind.as_str())
    .fetch_all(pool)
    .await?)
}

/// Whether `bot` has a `kind` grant of exactly `value`.
pub async fn has(pool: &SqlitePool, bot: &str, kind: GrantKind, value: &str) -> Result<bool> {
    Ok(sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM sandbox_grants WHERE bot_id = ?1 AND kind = ?2 AND value = ?3",
    )
    .bind(bot)
    .bind(kind.as_str())
    .bind(value)
    .fetch_one(pool)
    .await?
        > 0)
}

/// Whether `bot` may reach `host` (lower case, no trailing dot) by a grant, and which one.
pub async fn host_grant(pool: &SqlitePool, bot: &str, host: &str) -> Result<Option<String>> {
    let granted = values(pool, bot, GrantKind::Host).await?;
    Ok(granted.into_iter().find(|grant| host_matches(grant, host)))
}

/// `grant` covers `host`: the same name, or a subdomain of `*.name`.
pub fn host_matches(grant: &str, host: &str) -> bool {
    match grant.strip_prefix("*.") {
        Some(domain) => host
            .strip_suffix(domain)
            .is_some_and(|prefix| prefix.ends_with('.')),
        None => grant == host,
    }
}

/// Grants `bot` a `kind` `value`; `false` when it already had it. `reason` is the bot's.
pub async fn grant(
    pool: &SqlitePool,
    bot: &str,
    kind: GrantKind,
    value: &str,
    by: GrantedBy,
    reason: &str,
) -> Result<bool> {
    let now = now();
    let added = sqlx::query(
        "INSERT INTO sandbox_grants (bot_id, kind, value, granted_by, reason, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT (bot_id, kind, value) DO NOTHING",
    )
    .bind(bot)
    .bind(kind.as_str())
    .bind(value)
    .bind(by.as_str())
    .bind(reason)
    .bind(&now)
    .execute(pool)
    .await?
    .rows_affected()
        > 0;
    if added {
        security_log::record(
            pool,
            NewEvent {
                actor_kind: match by {
                    GrantedBy::Operator => ActorKind::Operator,
                    GrantedBy::Reviewer | GrantedBy::Learned => ActorKind::System,
                },
                actor_id: String::new(),
                kind: "sandbox_widened".to_owned(),
                subject: format!("{bot} {}:{value}", kind.as_str()),
                detail: serde_json::json!({
                    "bot": bot,
                    "kind": kind.as_str(),
                    "value": value,
                    "grantedBy": by.as_str(),
                    "reason": reason,
                }),
            },
        )
        .await?;
    }
    Ok(added)
}

/// Removes a grant; `false` when there was none. Only the operator removes grants.
pub async fn revoke(pool: &SqlitePool, bot: &str, kind: GrantKind, value: &str) -> Result<bool> {
    let removed =
        sqlx::query("DELETE FROM sandbox_grants WHERE bot_id = ?1 AND kind = ?2 AND value = ?3")
            .bind(bot)
            .bind(kind.as_str())
            .bind(value)
            .execute(pool)
            .await?
            .rows_affected()
            > 0;
    if removed {
        security_log::record(
            pool,
            NewEvent {
                actor_kind: ActorKind::Operator,
                actor_id: String::new(),
                kind: "sandbox_grant_removed".to_owned(),
                subject: format!("{bot} {}:{value}", kind.as_str()),
                detail: serde_json::json!({ "bot": bot, "kind": kind.as_str(), "value": value }),
            },
        )
        .await?;
    }
    Ok(removed)
}

/// Grants, one bot's or every bot's, newest first.
pub async fn list(pool: &SqlitePool, bot: Option<&str>) -> Result<Vec<Grant>> {
    Ok(sqlx::query_as(
        "SELECT bot_id, kind, value, granted_by, reason, created_at, last_used_at
         FROM sandbox_grants WHERE (?1 IS NULL OR bot_id = ?1)
         ORDER BY created_at DESC, bot_id, kind, value",
    )
    .bind(bot)
    .fetch_all(pool)
    .await?)
}

/// Notes that a grant was used now.
pub async fn touch(pool: &SqlitePool, bot: &str, kind: GrantKind, value: &str) -> Result<()> {
    sqlx::query(
        "UPDATE sandbox_grants SET last_used_at = ?4 WHERE bot_id = ?1 AND kind = ?2 AND value = ?3",
    )
    .bind(bot)
    .bind(kind.as_str())
    .bind(value)
    .bind(now())
    .execute(pool)
    .await?;
    Ok(())
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

#[cfg(test)]
#[path = "sandbox_grants_tests.rs"]
mod tests;
