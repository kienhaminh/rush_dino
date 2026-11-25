use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

use rushdino_common::{error::RefusalKind, models::DESKTOP_CONVERSATION_ID, AppError, Result};

/// Database ID of the seeded primary bot (`Dino`).
pub const MAIN_BOT_ID: &str = "main";

/// Default template for the primary bot when `bots` has not been seeded (e.g. isolated unit tests).
pub fn default_main_template() -> AgentTemplate {
    AgentTemplate {
        name: MAIN_BOT_ID.to_owned(),
        display_name: Some("Dino".to_owned()),
        description: "Primary workspace bot".to_owned(),
        system_prompt: "You are Dino, a concise, capable local-first AI assistant.".to_owned(),
        rules: Some(
            "Coordinate with peer bots when specialist work helps. Keep replies direct, verified, and in the user's language."
                .to_owned(),
        ),
        icon: Some("🦕".to_owned()),
        tools: None,
        skills: None,
        color: None,
        model: None,
        model_tier: None,
        inbox_enabled: true,
        claim_tags: None,
        temperament: None,
        owns: None,
        anti_jobs: None,
        oversight: Some(OversightLevel::HandOver),
        proof_requirements: None,
        space_owner: None,
        sandbox_policy: None,
    }
}

fn default_inbox_enabled() -> bool {
    true
}

/// A bot's behavioral autonomy tier, bounded by and never widening the install-wide Security level.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum OversightLevel {
    HandOver,
    #[default]
    Review,
    Approve,
}

impl OversightLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::HandOver => "hand_over",
            Self::Review => "review",
            Self::Approve => "approve",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "hand_over" | "hand-over" => Some(Self::HandOver),
            "review" => Some(Self::Review),
            "approve" => Some(Self::Approve),
            _ => None,
        }
    }

    pub fn strictness_rank(self) -> u8 {
        match self {
            Self::HandOver => 0,
            Self::Review => 1,
            Self::Approve => 2,
        }
    }

    pub fn is_stricter_or_equal(self, baseline: Self) -> bool {
        self.strictness_rank() >= baseline.strictness_rank()
    }
}

/// Represents a named bot definition stored in SQLite (`bots` table).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AgentTemplate {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    pub description: String,
    pub system_prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<String>,
    pub icon: Option<String>,
    /// Informational list of tools available to this bot (e.g. "shell,web_search").
    #[serde(default)]
    pub tools: Option<String>,
    /// Informational list of skills available to this bot (e.g. "writing").
    #[serde(default)]
    pub skills: Option<String>,
    /// UI hint — a hex color or named color string for the bot's visual identity.
    #[serde(default)]
    pub color: Option<String>,
    /// Optional model identifier (e.g. "gpt-4o", "claude-sonnet-4-20250514").
    #[serde(default)]
    pub model: Option<String>,
    /// Capability tier: "fast", "balanced" or "deep".
    #[serde(default)]
    pub model_tier: Option<String>,
    /// Whether this bot auto-consumes inbox messages (defaults to true).
    #[serde(default = "default_inbox_enabled")]
    pub inbox_enabled: bool,
    /// Informational list of claim tags.
    #[serde(default)]
    pub claim_tags: Option<String>,
    /// Permanent personality trait(s).
    #[serde(default)]
    pub temperament: Option<String>,
    /// What this bot owns (deliverables and definition of done).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owns: Option<String>,
    /// Actions prohibited without explicit approval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anti_jobs: Option<String>,
    /// Behavioral autonomy tier (`hand_over`, `review`, `approve`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oversight: Option<OversightLevel>,
    /// Required proof of work before reporting completion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof_requirements: Option<String>,
    /// Space id that owns this bot while that Space is enabled; `None` for DB-managed bots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_owner: Option<String>,
    /// Optional sandbox policy loaded from `{agents_dir}/{name}/sandbox.yaml`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_policy: Option<rushdino_security::policy::types::SandboxPolicy>,
}

/// Manages bot definitions backed by SQLite `bots`, per-bot workspace folders under
/// `agents_dir`, and transient bots contributed by currently enabled Spaces.
#[derive(Clone)]
pub struct AgentManager {
    agents_dir: PathBuf,
    pool: Option<Arc<SqlitePool>>,
    bots: Arc<RwLock<BTreeMap<String, AgentTemplate>>>,
    space_teammates: Arc<RwLock<Vec<AgentTemplate>>>,
}

impl AgentManager {
    /// Creates an in-memory manager (for isolated unit tests without a DB pool).
    pub fn new(agents_dir: PathBuf) -> Self {
        Self {
            agents_dir,
            pool: None,
            bots: Arc::new(RwLock::new(BTreeMap::new())),
            space_teammates: Arc::new(RwLock::new(Vec::new())),
        }
    }

    /// Creates a SQLite-backed manager. Call `hydrate().await` after construction.
    pub fn with_pool(pool: Arc<SqlitePool>, agents_dir: PathBuf) -> Self {
        Self {
            agents_dir,
            pool: Some(pool),
            bots: Arc::new(RwLock::new(BTreeMap::new())),
            space_teammates: Arc::new(RwLock::new(Vec::new())),
        }
    }

    pub fn set_space_teammates(&self, templates: Vec<AgentTemplate>) {
        *self
            .space_teammates
            .write()
            .expect("space teammates lock poisoned") = templates;
    }

    pub fn agents_dir(&self) -> &Path {
        &self.agents_dir
    }

    /// Loads all bot definitions from SQLite `bots` into the live in-memory map.
    pub async fn hydrate(&self) -> Result<()> {
        let Some(pool) = &self.pool else {
            return Ok(());
        };
        let rows = sqlx::query(
            "SELECT id, display_name, description, system_prompt, rules, icon, tools, skills, \
             color, model, model_tier, inbox_enabled, claim_tags, temperament, owns, anti_jobs, \
             oversight, proof_requirements \
             FROM bots ORDER BY id",
        )
        .fetch_all(pool.as_ref())
        .await?;

        let mut loaded = BTreeMap::new();
        for row in rows {
            let name: String = row.get("id");
            let display_raw: String = row.get("display_name");
            let oversight_raw: Option<String> = row.get("oversight");
            let mut template = AgentTemplate {
                name: name.clone(),
                display_name: non_empty_opt(display_raw),
                description: row.get("description"),
                system_prompt: row.get("system_prompt"),
                rules: row.get("rules"),
                icon: row.get("icon"),
                tools: row.get("tools"),
                skills: row.get("skills"),
                color: row.get("color"),
                model: row.get("model"),
                model_tier: row.get("model_tier"),
                inbox_enabled: row.get::<i64, _>("inbox_enabled") != 0,
                claim_tags: row.get("claim_tags"),
                temperament: row.get("temperament"),
                owns: row.get("owns"),
                anti_jobs: row.get("anti_jobs"),
                oversight: oversight_raw.as_deref().and_then(OversightLevel::parse),
                proof_requirements: row.get("proof_requirements"),
                space_owner: None,
                sandbox_policy: None,
            };
            template.sandbox_policy = rushdino_security::policy::types::SandboxPolicy::load_for_agent(
                &self.agents_dir,
                &name,
            )
            .ok()
            .flatten();
            loaded.insert(name, template);
        }

        *self.bots.write().expect("bots lock poisoned") = loaded;
        Ok(())
    }

    /// Rejects names that could escape the workspace directory via path traversal,
    /// or whose conversation id (lowercased, spaces to dashes) collides with `desktop`.
    fn validate_name(name: &str) -> Result<()> {
        if name.is_empty() || name.contains('/') || name.contains('\\') || name.starts_with('.') {
            return Err(AppError::Validation(format!(
                "invalid agent name: {name:?}"
            )));
        }
        let normalized = name.to_lowercase().replace(' ', "-");
        if normalized == DESKTOP_CONVERSATION_ID {
            return Err(AppError::Validation(format!(
                "agent name {name:?} is reserved for the desktop conversation"
            )));
        }
        Ok(())
    }

    /// Returns the primary bot (`main` / Dino) from SQLite or its default definition.
    pub fn get_main(&self) -> AgentTemplate {
        self.bots
            .read()
            .expect("bots lock poisoned")
            .get(MAIN_BOT_ID)
            .cloned()
            .unwrap_or_else(default_main_template)
    }

    /// Reads a bot definition from SQLite-hydrated cache or active Spaces.
    pub fn get(&self, name: &str) -> Option<AgentTemplate> {
        Self::validate_name(name).ok()?;
        let cached = self.bots.read().expect("bots lock poisoned").get(name).cloned();
        let mut template = match cached {
            Some(bot) => bot,
            None if name == MAIN_BOT_ID => default_main_template(),
            None => self
                .space_teammates
                .read()
                .expect("space teammates lock poisoned")
                .iter()
                .find(|template| template.name == name)
                .cloned()?,
        };
        template.sandbox_policy =
            rushdino_security::policy::types::SandboxPolicy::load_for_agent(&self.agents_dir, name)
                .ok()
                .flatten();
        Some(template)
    }

    /// Lists all peer bots from the DB-hydrated store plus active Space bots (excluding `main`).
    pub fn list(&self) -> Vec<AgentTemplate> {
        let mut seen_names: HashSet<String> = HashSet::new();
        let mut out: Vec<AgentTemplate> = Vec::new();
        {
            let bots = self.bots.read().expect("bots lock poisoned");
            for mut template in bots.values().cloned() {
                if template.name == MAIN_BOT_ID {
                    continue;
                }
                if seen_names.insert(template.name.clone()) {
                    template.sandbox_policy =
                        rushdino_security::policy::types::SandboxPolicy::load_for_agent(
                            &self.agents_dir,
                            &template.name,
                        )
                        .ok()
                        .flatten();
                    out.push(template);
                }
            }
        }

        let space_teammates = self
            .space_teammates
            .read()
            .expect("space teammates lock poisoned")
            .clone();
        for mut template in space_teammates {
            if seen_names.insert(template.name.clone()) {
                template.sandbox_policy =
                    rushdino_security::policy::types::SandboxPolicy::load_for_agent(
                        &self.agents_dir,
                        &template.name,
                    )
                    .ok()
                    .flatten();
                out.push(template);
            }
        }
        out
    }

    fn ensure_not_space_owned(&self, name: &str, space_owner: Option<&str>) -> Result<()> {
        if space_owner.is_some()
            || self
                .get(name)
                .is_some_and(|existing| existing.space_owner.is_some())
        {
            return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "space_owned",
                message: format!(
                    "bot `{name}` is owned by a Space and cannot be overwritten"
                ),
            });
        }
        Ok(())
    }

    /// Persists a bot definition to SQLite (`bots` table) and updates the live cache.
    pub async fn save_bot(&self, template: &AgentTemplate) -> Result<()> {
        Self::validate_name(&template.name)?;
        self.ensure_not_space_owned(&template.name, template.space_owner.as_deref())?;

        if let Some(pool) = &self.pool {
            let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            sqlx::query(
                "INSERT INTO bots (
                    id, display_name, description, system_prompt, rules, icon, tools, skills,
                    color, model, model_tier, inbox_enabled, claim_tags, temperament, owns,
                    anti_jobs, oversight, proof_requirements, created_at, updated_at
                 ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT(id) DO UPDATE SET
                    display_name = excluded.display_name,
                    description = excluded.description,
                    system_prompt = excluded.system_prompt,
                    rules = excluded.rules,
                    icon = excluded.icon,
                    tools = excluded.tools,
                    skills = excluded.skills,
                    color = excluded.color,
                    model = excluded.model,
                    model_tier = excluded.model_tier,
                    inbox_enabled = excluded.inbox_enabled,
                    claim_tags = excluded.claim_tags,
                    temperament = excluded.temperament,
                    owns = excluded.owns,
                    anti_jobs = excluded.anti_jobs,
                    oversight = excluded.oversight,
                    proof_requirements = excluded.proof_requirements,
                    updated_at = excluded.updated_at",
            )
            .bind(&template.name)
            .bind(template.display_name.as_deref().unwrap_or(""))
            .bind(&template.description)
            .bind(&template.system_prompt)
            .bind(template.rules.as_deref())
            .bind(template.icon.as_deref())
            .bind(template.tools.as_deref())
            .bind(template.skills.as_deref())
            .bind(template.color.as_deref())
            .bind(template.model.as_deref())
            .bind(template.model_tier.as_deref())
            .bind(i64::from(template.inbox_enabled))
            .bind(template.claim_tags.as_deref())
            .bind(template.temperament.as_deref())
            .bind(template.owns.as_deref())
            .bind(template.anti_jobs.as_deref())
            .bind(template.oversight.map(|level| level.as_str()))
            .bind(template.proof_requirements.as_deref())
            .bind(&now)
            .bind(&now)
            .execute(pool.as_ref())
            .await?;
        }

        let mut stored = template.clone();
        stored.space_owner = None;
        self.bots
            .write()
            .expect("bots lock poisoned")
            .insert(template.name.clone(), stored);
        Ok(())
    }

    /// Saves a bot into the live in-memory map (used by synchronous unit tests without a DB pool).
    pub fn save(&self, template: &AgentTemplate) -> Result<PathBuf> {
        Self::validate_name(&template.name)?;
        self.ensure_not_space_owned(&template.name, template.space_owner.as_deref())?;
        let mut stored = template.clone();
        stored.space_owner = None;
        self.bots
            .write()
            .expect("bots lock poisoned")
            .insert(template.name.clone(), stored);
        Ok(self.agents_dir.join(&template.name))
    }

    /// Deletes a bot from SQLite (`bots` table), removes it from cache, and deletes its workspace folder.
    pub async fn delete_bot(&self, name: &str) -> Result<()> {
        Self::validate_name(name)?;
        if name == MAIN_BOT_ID {
            return Err(AppError::Validation(
                "primary bot `main` cannot be deleted".to_owned(),
            ));
        }
        if let Some(owner) = self.get(name).and_then(|template| template.space_owner) {
            return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "space_owned",
                message: format!(
                    "bot `{name}` is owned by space `{owner}` and cannot be deleted"
                ),
            });
        }
        if let Some(pool) = &self.pool {
            sqlx::query("DELETE FROM bots WHERE id = ?")
                .bind(name)
                .execute(pool.as_ref())
                .await?;
        }
        self.bots.write().expect("bots lock poisoned").remove(name);
        let workspace_dir = self.agents_dir.join(name);
        if workspace_dir.exists() {
            fs::remove_dir_all(&workspace_dir)?;
        }
        Ok(())
    }

    /// Removes a bot from the live in-memory map and cleans up its workspace folder.
    pub fn delete(&self, name: &str) -> Result<()> {
        Self::validate_name(name)?;
        if name == MAIN_BOT_ID {
            return Err(AppError::Validation(
                "primary bot `main` cannot be deleted".to_owned(),
            ));
        }
        if let Some(owner) = self.get(name).and_then(|template| template.space_owner) {
            return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: "space_owned",
                message: format!(
                    "bot `{name}` is owned by space `{owner}` and cannot be deleted"
                ),
            });
        }
        self.bots.write().expect("bots lock poisoned").remove(name);
        let workspace_dir = self.agents_dir.join(name);
        if workspace_dir.exists() {
            fs::remove_dir_all(&workspace_dir)?;
        }
        Ok(())
    }
}

fn non_empty_opt(raw: String) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}
