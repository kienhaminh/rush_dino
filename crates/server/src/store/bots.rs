//! SQLite store for per-bot identity and model/effort configuration.
//! Shared system guidelines in `crates/agent/src/prompts/system.md` stay separate from this table.
//! `main` is seeded as the default non-deletable bot and has no special runtime privileges.
use chrono::Utc;
use rushdino_agent::provider::types::ThinkingLevel;
use rushdino_agent::{prompt::BotIdentity, team::BotPermission};
use rushdino_common::{AppError, Result, db};
use sqlx::{Row, SqlitePool, sqlite::SqliteRow};

use crate::constants::DEFAULT_MAIN_NAME;
pub use crate::constants::MAIN_BOT_ID;

/// Per-bot editable profile record (excludes shared system guidelines).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotRecord {
    pub id: String,
    pub name: String,
    pub instructions: String,
    pub profile_id: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permissions: Vec<BotPermission>,
}

/// Partial update payload for [`BotStore::update`].
/// Outer `Option` controls whether to touch the field; inner `Option` sets or clears nullable fields.
#[derive(Debug, Default)]
pub struct BotUpdate<'a> {
    pub name: Option<&'a str>,
    pub instructions: Option<&'a str>,
    pub profile_id: Option<Option<&'a str>>,
    pub model: Option<Option<&'a str>>,
    pub effort: Option<Option<&'a str>>,
    pub permissions: Option<&'a [BotPermission]>,
}

impl BotRecord {
    pub fn is_default(&self) -> bool {
        self.id == MAIN_BOT_ID
    }

    /// Builds a [`BotIdentity`] for `rushdino_agent::prompt` without duplicating system rules.
    pub fn as_identity(&self) -> BotIdentity<'_> {
        let instructions = self.instructions.trim();
        BotIdentity {
            name: &self.name,
            instructions: (!instructions.is_empty()).then_some(instructions),
            tone: None,
        }
    }
}

#[derive(Clone)]
pub struct BotStore {
    pool: SqlitePool,
}

impl BotStore {
    pub async fn new(pool: SqlitePool) -> Result<Self> {
        db::run_migrations(&pool).await?;
        let now = Utc::now().to_rfc3339();
        let main_perms = BotPermission::encode_json(&BotPermission::all());
        sqlx::query(
            "INSERT OR IGNORE INTO bots (id, name, instructions, permissions, updated_at)
             VALUES (?1, ?2, '', ?3, ?4)",
        )
        .bind(MAIN_BOT_ID)
        .bind(DEFAULT_MAIN_NAME)
        .bind(&main_perms)
        .bind(&now)
        .execute(&pool)
        .await?;
        Ok(Self { pool })
    }

    pub async fn list(&self) -> Result<Vec<BotRecord>> {
        let rows = sqlx::query(
            "SELECT id, name, instructions, profile_id, model, effort, permissions FROM bots
             ORDER BY CASE WHEN id = ?1 THEN 0 ELSE 1 END, id ASC",
        )
        .bind(MAIN_BOT_ID)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(row_to_bot).collect()
    }

    pub async fn get(&self, id: &str) -> Result<BotRecord> {
        let row = sqlx::query(
            "SELECT id, name, instructions, profile_id, model, effort, permissions
             FROM bots WHERE id = ?1",
        )
        .bind(id.trim())
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("bot '{id}' not found")))?;
        row_to_bot(row)
    }

    pub async fn create(
        &self,
        id: &str,
        name: &str,
        instructions: &str,
        permissions: &[BotPermission],
    ) -> Result<BotRecord> {
        let id = validate_bot_id(id)?;
        let name = name.trim();
        if name.is_empty() {
            return Err(AppError::Validation("bot name must not be empty".into()));
        }
        let instructions = instructions.trim();
        let perms_json = BotPermission::encode_json(permissions);
        let dedup_perms = BotPermission::parse_json(&perms_json);
        let now = Utc::now().to_rfc3339();

        let res = sqlx::query(
            "INSERT OR IGNORE INTO bots (id, name, instructions, permissions, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )
        .bind(&id)
        .bind(name)
        .bind(instructions)
        .bind(&perms_json)
        .bind(&now)
        .execute(&self.pool)
        .await?;
        if res.rows_affected() == 0 {
            return Err(AppError::Conflict(format!("bot '{id}' already exists")));
        }

        Ok(BotRecord {
            id,
            name: name.to_owned(),
            instructions: instructions.to_owned(),
            profile_id: None,
            model: None,
            effort: None,
            permissions: dedup_perms,
        })
    }

    pub async fn update(&self, id: &str, patch: BotUpdate<'_>) -> Result<BotRecord> {
        let mut current = self.get(id).await?;
        if let Some(next_name) = patch.name.map(str::trim).filter(|n| !n.is_empty()) {
            current.name = next_name.to_owned();
        }
        if let Some(next_instructions) = patch.instructions {
            current.instructions = next_instructions.trim().to_owned();
        }
        if let Some(profile_id) = patch.profile_id {
            current.profile_id = normalize_opt(profile_id);
        }
        if let Some(model) = patch.model {
            current.model = normalize_opt(model);
        }
        if let Some(effort) = patch.effort {
            current.effort = match normalize_opt(effort) {
                Some(raw) => {
                    let parsed: ThinkingLevel = raw.parse()?;
                    Some(parsed.as_str().to_owned())
                }
                None => None,
            };
        }
        if let Some(perms) = patch.permissions {
            let encoded = BotPermission::encode_json(perms);
            current.permissions = BotPermission::parse_json(&encoded);
        }
        let perms_json = BotPermission::encode_json(&current.permissions);
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "UPDATE bots
             SET name = ?1, instructions = ?2, profile_id = ?3, model = ?4, effort = ?5,
                 permissions = ?6, updated_at = ?7
             WHERE id = ?8",
        )
        .bind(&current.name)
        .bind(&current.instructions)
        .bind(&current.profile_id)
        .bind(&current.model)
        .bind(&current.effort)
        .bind(&perms_json)
        .bind(&now)
        .bind(&current.id)
        .execute(&self.pool)
        .await?;
        Ok(current)
    }

    pub async fn delete(&self, id: &str) -> Result<()> {
        let id = id.trim();
        if id == MAIN_BOT_ID {
            return Err(AppError::Validation(
                "cannot delete the default main bot".into(),
            ));
        }
        let res = sqlx::query("DELETE FROM bots WHERE id = ?1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        if res.rows_affected() == 0 {
            return Err(AppError::NotFound(format!("bot '{id}' not found")));
        }
        Ok(())
    }
}

fn normalize_opt(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn validate_bot_id(raw: &str) -> Result<String> {
    let id = raw.trim().to_ascii_lowercase();
    if id.is_empty()
        || id.len() > 48
        || !id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        || !id
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    {
        return Err(AppError::Validation(format!(
            "invalid bot id '{raw}' (use 1-48 lowercase letters, digits, '-' or '_')"
        )));
    }
    Ok(id)
}

fn row_to_bot(row: SqliteRow) -> Result<BotRecord> {
    let perms_raw: String = row.try_get("permissions")?;
    Ok(BotRecord {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        instructions: row.try_get("instructions")?,
        profile_id: row.try_get("profile_id")?,
        model: row.try_get("model")?,
        effort: row.try_get("effort")?,
        permissions: BotPermission::parse_json(&perms_raw),
    })
}
