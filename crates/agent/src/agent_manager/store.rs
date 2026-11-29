use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::PathBuf,
};

use sqlx::Row;

use rushdino_common::{error::RefusalKind, AppError, Result};

use super::{
    non_empty_opt,
    template::{default_main_template, AgentTemplate, BotAvatarSpec, OversightLevel, MAIN_BOT_ID},
    AgentManager,
};

impl AgentManager {
    /// Loads all bot definitions from SQLite `bots` into the live in-memory map.
    pub async fn hydrate(&self) -> Result<()> {
        let Some(pool) = &self.pool else {
            return Ok(());
        };
        let rows = sqlx::query(
            "SELECT id, display_name, description, system_prompt, rules, icon, tools, skills, \
             color, avatar_json, profile_id, model, model_tier, effort, inbox_enabled, claim_tags, temperament, \
             owns, anti_jobs, oversight, proof_requirements, space_id, is_space_lead \
             FROM bots ORDER BY id",
        )
        .fetch_all(pool.as_ref())
        .await?;

        let mut loaded = BTreeMap::new();
        for row in rows {
            let name: String = row.get("id");
            let display_raw: String = row.get("display_name");
            let space_id_raw: Option<String> = row.get("space_id");
            let space_id = space_id_raw.and_then(non_empty_opt);
            let is_space_lead = row.get::<i64, _>("is_space_lead") != 0 && space_id.is_some();
            let oversight_raw: Option<String> = row.get("oversight");
            let effort_raw: Option<String> = row.get("effort");
            let avatar_raw: Option<String> = row.get("avatar_json");
            let avatar = avatar_raw
                .as_deref()
                .and_then(|raw| serde_json::from_str::<BotAvatarSpec>(raw).ok());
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
                avatar,
                profile_id: row.get("profile_id"),
                model: row.get("model"),
                model_tier: row.get("model_tier"),
                effort: effort_raw
                    .as_deref()
                    .and_then(rushdino_providers::types::ThinkingLevel::parse),
                inbox_enabled: row.get::<i64, _>("inbox_enabled") != 0,
                claim_tags: row.get("claim_tags"),
                temperament: row.get("temperament"),
                owns: row.get("owns"),
                anti_jobs: row.get("anti_jobs"),
                oversight: oversight_raw.as_deref().and_then(OversightLevel::parse),
                proof_requirements: row.get("proof_requirements"),
                space_owner: None,
                space_id,
                space_lead: is_space_lead,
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

        let space_id = template
            .space_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let space_lead = template.space_lead && space_id.is_some();

        if let Some(pool) = &self.pool {
            let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            let avatar_json = template
                .avatar
                .as_ref()
                .and_then(|avatar| serde_json::to_string(avatar).ok());
            sqlx::query(
                "INSERT INTO bots (
                    id, display_name, description, system_prompt, rules, icon, tools, skills,
                    color, avatar_json, profile_id, model, model_tier, effort, inbox_enabled, claim_tags,
                    temperament, owns, anti_jobs, oversight, proof_requirements, space_id, is_space_lead,
                    created_at, updated_at
                 ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT(id) DO UPDATE SET
                    display_name = excluded.display_name,
                    description = excluded.description,
                    system_prompt = excluded.system_prompt,
                    rules = excluded.rules,
                    icon = excluded.icon,
                    tools = excluded.tools,
                    skills = excluded.skills,
                    color = excluded.color,
                    avatar_json = excluded.avatar_json,
                    profile_id = excluded.profile_id,
                    model = excluded.model,
                    model_tier = excluded.model_tier,
                    effort = excluded.effort,
                    inbox_enabled = excluded.inbox_enabled,
                    claim_tags = excluded.claim_tags,
                    temperament = excluded.temperament,
                    owns = excluded.owns,
                    anti_jobs = excluded.anti_jobs,
                    oversight = excluded.oversight,
                    proof_requirements = excluded.proof_requirements,
                    space_id = excluded.space_id,
                    is_space_lead = excluded.is_space_lead,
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
            .bind(avatar_json.as_deref())
            .bind(template.profile_id.as_deref())
            .bind(template.model.as_deref())
            .bind(template.model_tier.as_deref())
            .bind(template.effort.as_ref().map(|level| level.as_str()))
            .bind(i64::from(template.inbox_enabled))
            .bind(template.claim_tags.as_deref())
            .bind(template.temperament.as_deref())
            .bind(template.owns.as_deref())
            .bind(template.anti_jobs.as_deref())
            .bind(template.oversight.map(|level| level.as_str()))
            .bind(template.proof_requirements.as_deref())
            .bind(space_id.as_deref())
            .bind(i64::from(space_lead))
            .bind(&now)
            .bind(&now)
            .execute(pool.as_ref())
            .await?;
        }

        let mut stored = template.clone();
        stored.space_owner = None;
        stored.space_id = space_id;
        stored.space_lead = space_lead;
        self.bots
            .write()
            .expect("bots lock poisoned")
            .insert(template.name.clone(), stored);
        Ok(())
    }

    /// Updates a bot's own self-managed `rules` in SQLite and live cache.
    pub async fn update_self_rules(&self, bot_id: &str, rules: &str) -> Result<()> {
        Self::validate_name(bot_id)?;
        self.ensure_not_space_owned(bot_id, None)?;
        let trimmed = rules.trim();
        if trimmed.chars().count() > 4000 {
            return Err(AppError::Validation(
                "self rules must be 4000 characters or fewer".to_owned(),
            ));
        }
        let mut template = self
            .get(bot_id)
            .ok_or_else(|| AppError::NotFound(format!("bot `{bot_id}` not found")))?;
        template.rules = (!trimmed.is_empty()).then(|| trimmed.to_owned());
        self.save_bot(&template).await
    }

    /// Saves a bot into the live in-memory map (used by synchronous unit tests without a DB pool).
    pub fn save(&self, template: &AgentTemplate) -> Result<PathBuf> {
        Self::validate_name(&template.name)?;
        self.ensure_not_space_owned(&template.name, template.space_owner.as_deref())?;
        let mut stored = template.clone();
        stored.space_owner = None;
        stored.space_id = template
            .space_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        stored.space_lead = template.space_lead && stored.space_id.is_some();
        self.bots
            .write()
            .expect("bots lock poisoned")
            .insert(template.name.clone(), stored);
        Ok(self.agents_dir.join(&template.name))
    }

    /// Deletes a bot from SQLite (`bots` table), removes it from cache, and deletes its workspace folder.
    pub async fn delete_bot(&self, name: &str) -> Result<()> {
        self.validate_deletable(name)?;
        if let Some(pool) = &self.pool {
            sqlx::query("DELETE FROM bots WHERE id = ?")
                .bind(name)
                .execute(pool.as_ref())
                .await?;
            crate::agent_message_store::AgentMessageStore::new(pool.clone())
                .fail_undelivered_for_agent(name, "recipient bot was deleted")
                .await?;
        }
        self.remove_cached_and_workspace(name)
    }

    /// Removes a bot from the live in-memory map and cleans up its workspace folder.
    pub fn delete(&self, name: &str) -> Result<()> {
        self.validate_deletable(name)?;
        self.remove_cached_and_workspace(name)
    }

    fn validate_deletable(&self, name: &str) -> Result<()> {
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
        Ok(())
    }

    fn remove_cached_and_workspace(&self, name: &str) -> Result<()> {
        self.bots.write().expect("bots lock poisoned").remove(name);
        let workspace_dir = self.agents_dir.join(name);
        if workspace_dir.exists() {
            fs::remove_dir_all(&workspace_dir)?;
        }
        Ok(())
    }
}
