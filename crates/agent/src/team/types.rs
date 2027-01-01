//! Domain types, granular permissions, and runtime boundary for peer bot management.
use std::{fmt, str::FromStr};

use async_trait::async_trait;
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};

/// Granular `<resource>:<action>` capability granted to a bot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BotPermission {
    #[serde(rename = "bots:create")]
    BotsCreate,
    #[serde(rename = "bots:update")]
    BotsUpdate,
    #[serde(rename = "bots:delete")]
    BotsDelete,
    #[serde(rename = "bots:grant")]
    BotsGrant,
    #[serde(rename = "tasks:create")]
    TasksCreate,
    #[serde(rename = "tasks:assign")]
    TasksAssign,
    #[serde(rename = "tasks:cancel")]
    TasksCancel,
}

impl BotPermission {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BotsCreate => "bots:create",
            Self::BotsUpdate => "bots:update",
            Self::BotsDelete => "bots:delete",
            Self::BotsGrant => "bots:grant",
            Self::TasksCreate => "tasks:create",
            Self::TasksAssign => "tasks:assign",
            Self::TasksCancel => "tasks:cancel",
        }
    }

    /// Full permission set granted to the seeded `main` bot by default.
    pub fn all() -> Vec<Self> {
        vec![
            Self::BotsCreate,
            Self::BotsUpdate,
            Self::BotsDelete,
            Self::BotsGrant,
            Self::TasksCreate,
            Self::TasksAssign,
            Self::TasksCancel,
        ]
    }

    /// Parses a JSON array of permission strings stored in SQLite, ignoring malformed entries.
    pub fn parse_json(raw: &str) -> Vec<Self> {
        serde_json::from_str::<Vec<Self>>(raw).unwrap_or_default()
    }

    /// Serializes a deduplicated permission list into compact JSON for SQLite persistence.
    pub fn encode_json(perms: &[Self]) -> String {
        let mut dedup = Vec::with_capacity(perms.len());
        for &perm in perms {
            if !dedup.contains(&perm) {
                dedup.push(perm);
            }
        }
        serde_json::to_string(&dedup).unwrap_or_else(|_| "[]".to_owned())
    }

    /// Enforces `bots:grant` and anti-escalation: a bot may only grant permissions it holds.
    pub fn validate_grant(caller_perms: &[Self], requested: &[Self]) -> Result<()> {
        if !caller_perms.contains(&Self::BotsGrant) {
            return Err(AppError::Validation(
                "permission denied: missing 'bots:grant' to grant or modify bot permissions".into(),
            ));
        }
        for &perm in requested {
            if !caller_perms.contains(&perm) {
                return Err(AppError::Validation(format!(
                    "permission denied: cannot grant '{}' because caller does not hold it",
                    perm.as_str()
                )));
            }
        }
        Ok(())
    }
}

impl fmt::Display for BotPermission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for BotPermission {
    type Err = AppError;

    fn from_str(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "bots:create" => Ok(Self::BotsCreate),
            "bots:update" => Ok(Self::BotsUpdate),
            "bots:delete" => Ok(Self::BotsDelete),
            "bots:grant" => Ok(Self::BotsGrant),
            "tasks:create" => Ok(Self::TasksCreate),
            "tasks:assign" => Ok(Self::TasksAssign),
            "tasks:cancel" => Ok(Self::TasksCancel),
            other => Err(AppError::Validation(format!(
                "unknown bot permission '{other}'"
            ))),
        }
    }
}

/// Lightweight summary of a peer bot returned via `team(action="list")`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotInfo {
    pub id: String,
    pub name: String,
    pub instructions: String,
    #[serde(default)]
    pub permissions: Vec<BotPermission>,
    pub is_default: bool,
}

/// Input for creating a new peer bot via [`TeamRuntime::create_bot`].
#[derive(Debug, Clone)]
pub struct NewBot {
    pub id: Option<String>,
    pub name: String,
    pub instructions: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permissions: Vec<BotPermission>,
}

/// Partial update for an existing peer bot via [`TeamRuntime::update_bot`].
#[derive(Debug, Clone, Default)]
pub struct BotUpdate {
    pub id: String,
    pub name: Option<String>,
    pub instructions: Option<String>,
    pub model: Option<Option<String>>,
    pub effort: Option<Option<String>>,
    pub permissions: Option<Vec<BotPermission>>,
}

/// Runtime boundary implemented by `rushdino-server` to list and manage peer bots without
/// introducing a crate cycle.
#[async_trait]
pub trait TeamRuntime: Send + Sync {
    async fn list_bots(&self) -> Result<Vec<BotInfo>>;

    /// Returns the granted permissions for `bot_id` (defaults to scanning `list_bots`).
    async fn bot_permissions(&self, bot_id: &str) -> Result<Vec<BotPermission>> {
        let bots = self.list_bots().await?;
        Ok(bots
            .into_iter()
            .find(|b| b.id == bot_id)
            .map(|b| b.permissions)
            .unwrap_or_default())
    }

    async fn create_bot(&self, _bot: NewBot) -> Result<BotInfo> {
        Err(AppError::Agent("bot creation is not enabled".into()))
    }

    async fn update_bot(&self, _update: BotUpdate) -> Result<BotInfo> {
        Err(AppError::Agent("bot updates are not enabled".into()))
    }

    async fn delete_bot(&self, _bot_id: &str) -> Result<()> {
        Err(AppError::Agent("bot deletion is not enabled".into()))
    }
}
