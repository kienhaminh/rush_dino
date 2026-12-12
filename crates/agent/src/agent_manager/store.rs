use std::{collections::BTreeMap, fs, path::PathBuf};

use sqlx::Row;

use rushdino_common::{AppError, Result};

use super::{
    non_empty_opt,
    template::{
        default_avatar_for_roster, default_main_template, spread_peer_avatar_colors, AgentTemplate,
        BotAvatarSpec, MAIN_BOT_ID,
    },
    AgentManager,
};

async fn write_bot(
    connection: &mut sqlx::SqliteConnection,
    template: &AgentTemplate,
    avatar_json: Option<&str>,
) -> Result<()> {
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    sqlx::query(
        "INSERT INTO bots (
            id, display_name, description, system_prompt, rules, icon, skills,
            color, avatar_json, profile_id, model, model_tier, effort, inbox_enabled, claim_tags,
            temperament, created_at, updated_at
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
            display_name = excluded.display_name,
            description = excluded.description,
            system_prompt = excluded.system_prompt,
            rules = excluded.rules,
            icon = excluded.icon,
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
            updated_at = excluded.updated_at",
    )
    .bind(&template.name)
    .bind(template.display_name.as_deref().unwrap_or(""))
    .bind(&template.description)
    .bind(&template.system_prompt)
    .bind(template.rules.as_deref())
    .bind(template.icon.as_deref())
    .bind(template.skills.as_deref())
    .bind(template.color.as_deref())
    .bind(avatar_json)
    .bind(template.profile_id.as_deref())
    .bind(template.model.as_deref())
    .bind(template.model_tier.as_deref())
    .bind(template.effort.as_ref().map(|level| level.as_str()))
    .bind(i64::from(template.inbox_enabled))
    .bind(template.claim_tags.as_deref())
    .bind(template.temperament.as_deref())
    .bind(&now)
    .bind(&now)
    .execute(connection)
    .await?;
    Ok(())
}

impl AgentManager {
    /// Loads all bot definitions from SQLite `bots` into the live in-memory map.
    pub async fn hydrate(&self) -> Result<()> {
        let Some(pool) = &self.pool else {
            return Ok(());
        };
        let rows = sqlx::query(
            "SELECT id, display_name, description, system_prompt, rules, icon, skills, \
             color, avatar_json, profile_id, model, model_tier, effort, inbox_enabled, claim_tags, temperament \
             FROM bots ORDER BY id",
        )
        .fetch_all(pool.as_ref())
        .await?;

        let mut loaded = BTreeMap::new();
        for row in rows {
            let name: String = row.get("id");
            let display_raw: String = row.get("display_name");
            let effort_raw: Option<String> = row.get("effort");
            let avatar_raw: Option<String> = row.get("avatar_json");
            let avatar = avatar_raw
                .as_deref()
                .and_then(|raw| serde_json::from_str::<BotAvatarSpec>(raw).ok());
            let template = AgentTemplate {
                name: name.clone(),
                display_name: non_empty_opt(display_raw),
                description: row.get("description"),
                system_prompt: row.get("system_prompt"),
                rules: row.get("rules"),
                icon: row.get("icon"),
                tools: None,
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
            };
            loaded.insert(name, template);
        }

        let current: Vec<(String, Option<BotAvatarSpec>)> = loaded
            .values()
            .map(|t| (t.name.clone(), t.avatar.clone()))
            .collect();
        for (id, avatar) in spread_peer_avatar_colors(&current) {
            let json = serde_json::to_string(&avatar)
                .map_err(|e| AppError::Agent(format!("avatar json for {id}: {e}")))?;
            sqlx::query("UPDATE bots SET avatar_json = ? WHERE id = ?")
                .bind(&json)
                .bind(&id)
                .execute(pool.as_ref())
                .await?;
            if let Some(template) = loaded.get_mut(&id) {
                template.avatar = Some(avatar);
            }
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

    /// Reads a bot definition from the SQLite-hydrated cache.
    pub fn get(&self, name: &str) -> Option<AgentTemplate> {
        Self::validate_name(name).ok()?;
        let cached = self
            .bots
            .read()
            .expect("bots lock poisoned")
            .get(name)
            .cloned();
        match cached {
            Some(bot) => Some(bot),
            None if name == MAIN_BOT_ID => Some(default_main_template()),
            None => None,
        }
    }

    /// Lists all peer bots from the DB-hydrated store (excluding `main`).
    pub fn list(&self) -> Vec<AgentTemplate> {
        self.bots
            .read()
            .expect("bots lock poisoned")
            .values()
            .filter(|template| template.name != MAIN_BOT_ID)
            .cloned()
            .collect()
    }

    /// Persists a bot definition to SQLite (`bots` table) and updates the live cache.
    pub async fn save_bot(&self, template: &AgentTemplate) -> Result<()> {
        self.save_bot_inner(template, false, false).await
    }

    /// Rechecks the authoritative roster while holding SQLite's write lock before
    /// assigning an avatar to a new bot. Existing IDs retain their saved avatar.
    pub(crate) async fn save_bot_with_default_avatar(
        &self,
        template: &AgentTemplate,
        create: bool,
    ) -> Result<()> {
        self.save_bot_inner(template, true, create).await
    }

    async fn save_bot_inner(
        &self,
        template: &AgentTemplate,
        allocate: bool,
        create: bool,
    ) -> Result<()> {
        Self::validate_name(&template.name)?;
        let previous = self.get(&template.name);
        let mut saved = template.clone();

        if let Some(pool) = &self.pool {
            if allocate {
                let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
                let rows = sqlx::query("SELECT id, avatar_json FROM bots ORDER BY id")
                    .fetch_all(&mut *tx)
                    .await?;
                let roster: Vec<(String, Option<String>)> = rows
                    .into_iter()
                    .map(|row| (row.get("id"), row.get("avatar_json")))
                    .collect();
                let existing = roster.iter().find(|(id, _)| id == &template.name);
                if create && existing.is_some() {
                    return Err(AppError::Conflict(format!(
                        "a bot with id {:?} already exists",
                        template.name
                    )));
                }
                let avatar_json = if let Some((_, raw)) = existing {
                    saved.avatar = raw
                        .as_deref()
                        .and_then(|raw| serde_json::from_str(raw).ok());
                    raw.clone()
                } else {
                    let mut avatars: Vec<(String, Option<BotAvatarSpec>)> = roster
                        .into_iter()
                        .map(|(id, raw)| {
                            (
                                id,
                                raw.as_deref()
                                    .and_then(|raw| serde_json::from_str(raw).ok()),
                            )
                        })
                        .collect();
                    if !avatars.iter().any(|(id, _)| id == MAIN_BOT_ID) {
                        avatars.push((MAIN_BOT_ID.to_owned(), None));
                    }
                    let refs: Vec<_> = avatars
                        .iter()
                        .map(|(id, avatar)| (id.as_str(), avatar.as_ref()))
                        .collect();
                    saved.avatar = Some(default_avatar_for_roster(&saved.name, &refs));
                    saved
                        .avatar
                        .as_ref()
                        .map(serde_json::to_string)
                        .transpose()
                        .map_err(|e| {
                            AppError::Agent(format!("avatar json for {}: {e}", saved.name))
                        })?
                };
                write_bot(&mut tx, &saved, avatar_json.as_deref()).await?;
                tx.commit().await?;
            } else {
                let avatar_json = saved
                    .avatar
                    .as_ref()
                    .and_then(|avatar| serde_json::to_string(avatar).ok());
                let mut connection = pool.acquire().await?;
                write_bot(&mut connection, &saved, avatar_json.as_deref()).await?;
            }

            if let (Some(prev), Some(new_model)) = (
                previous,
                saved
                    .model
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty()),
            ) {
                let prev_model = prev.model.as_deref().map(str::trim);
                if prev_model != Some(new_model) {
                    if let Err(error) = crate::dreaming::sim::mark_bot_model_changed(
                        pool.as_ref(),
                        &saved.name,
                        new_model,
                    )
                    .await
                    {
                        tracing::warn!(bot = %saved.name, %error, "could not mark SIM entries stale after model change");
                    }
                }
            }
        }

        self.bots
            .write()
            .expect("bots lock poisoned")
            .insert(saved.name.clone(), saved);
        Ok(())
    }

    /// Updates a bot's own self-managed `rules` in SQLite and live cache.
    pub async fn update_self_rules(&self, bot_id: &str, rules: &str) -> Result<()> {
        Self::validate_name(bot_id)?;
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
        self.bots
            .write()
            .expect("bots lock poisoned")
            .insert(template.name.clone(), template.clone());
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
