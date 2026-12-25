use std::{collections::BTreeMap, fs, path::PathBuf};

use sqlx::Row;

use rushdino_common::{AppError, Result};

use super::{
    non_empty_opt,
    template::{
        default_avatar_for_roster, default_main_template, spread_peer_avatar_colors, AgentTemplate,
        BotAvatarSpec, MAIN_BOT_SLUG,
    },
    AgentManager, PeerIdentity,
};

async fn write_bot(
    connection: &mut sqlx::SqliteConnection,
    template: &AgentTemplate,
    avatar_json: Option<&str>,
    create: bool,
) -> Result<()> {
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let result = sqlx::query(
        "INSERT INTO bots (
            id, slug, is_main, display_name, description, system_prompt, rules, icon, skills,
            color, avatar_json, profile_id, model, model_tier, effort, inbox_enabled, claim_tags,
            temperament, created_at, updated_at
         ) SELECT ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?
         WHERE ? OR EXISTS (SELECT 1 FROM bots WHERE id=?)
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
            updated_at = excluded.updated_at
         WHERE NOT ?",
    )
    .bind(&template.id)
    .bind(&template.slug)
    .bind(template.is_main)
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
    .bind(create)
    .bind(&template.id)
    .bind(create)
    .execute(&mut *connection)
    .await
    .map_err(|error| match &error {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            AppError::Conflict(format!("bot slug already in use: {}", template.slug))
        }
        _ => error.into(),
    })?;
    if !create && result.rows_affected() == 0 {
        return Err(AppError::Conflict("The bot no longer exists".into()));
    }
    if create && result.rows_affected() == 0 {
        return Err(AppError::Conflict(format!(
            "a bot with id {:?} already exists",
            template.id
        )));
    }
    rushdino_context::sync_bot_by_id_in(connection, &template.id).await?;
    Ok(())
}

impl AgentManager {
    /// Loads all bot definitions from SQLite `bots` into the live in-memory map.
    pub async fn hydrate(&self) -> Result<()> {
        let Some(pool) = &self.pool else {
            return Ok(());
        };
        let rows = sqlx::query(
            "SELECT id, slug, is_main, display_name, description, system_prompt, rules, icon, skills, \
             color, avatar_json, profile_id, model, model_tier, effort, inbox_enabled, claim_tags, temperament \
             FROM bots ORDER BY id",
        )
        .fetch_all(pool.as_ref())
        .await?;

        let mut loaded = BTreeMap::new();
        for row in rows {
            let id: String = row.get("id");
            let slug: String = row.get("slug");
            let display_name = non_empty_opt(row.get("display_name"));
            let effort_raw: Option<String> = row.get("effort");
            let avatar_raw: Option<String> = row.get("avatar_json");
            let avatar = avatar_raw
                .as_deref()
                .and_then(|raw| serde_json::from_str::<BotAvatarSpec>(raw).ok());
            let template = AgentTemplate {
                id: id.clone(),
                is_main: row.get("is_main"),
                slug: slug.clone(),
                description: row.get("description"),
                system_prompt: crate::system_prompt::personality_body(
                    &slug,
                    display_name.as_deref(),
                    row.get("system_prompt"),
                )
                .to_owned(),
                display_name,
                rules: row.get("rules"),
                icon: row.get("icon"),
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
            loaded.insert(id, template);
        }

        let current: Vec<(String, Option<BotAvatarSpec>)> = loaded
            .values()
            .map(|t| {
                (
                    if t.is_main {
                        MAIN_BOT_SLUG.into()
                    } else {
                        t.id.clone()
                    },
                    t.avatar.clone(),
                )
            })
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
            .values()
            .find(|t| t.is_main)
            .cloned()
            .unwrap_or_else(default_main_template)
    }

    pub fn is_main(&self, id: &str) -> bool {
        self.bots
            .read()
            .expect("bots lock poisoned")
            .get(id)
            .is_some_and(|b| b.is_main)
    }

    /// Durable activity always points to an exact key. A stale slug must
    /// never be interpreted as a request to wake its replacement.
    pub(crate) fn get_by_id(&self, id: &str) -> Option<AgentTemplate> {
        self.bots
            .read()
            .expect("bots lock poisoned")
            .get(id)
            .cloned()
    }

    /// Resolve a human selector once. Never reinterpret a missing UUID as a slug.
    pub fn get(&self, selector: &str) -> Option<AgentTemplate> {
        Self::validate_name(selector).ok()?;
        if selector == MAIN_BOT_SLUG {
            return Some(self.get_main());
        }
        if let Ok(id) = uuid::Uuid::try_parse(selector) {
            return self.get_by_id(&id.to_string());
        }
        self.bots
            .read()
            .expect("bots lock poisoned")
            .values()
            .find(|b| b.slug.eq_ignore_ascii_case(selector))
            .cloned()
    }

    pub fn resolve(&self, selector: &str) -> Result<String> {
        self.get(selector)
            .map(|b| b.id)
            .ok_or_else(|| AppError::NotFound(format!("unknown bot: {selector}")))
    }

    /// Lists all peer bots from the DB-hydrated store (excluding `main`).
    pub fn list(&self) -> Vec<AgentTemplate> {
        self.bots
            .read()
            .expect("bots lock poisoned")
            .values()
            .filter(|template| !template.is_main)
            .cloned()
            .collect()
    }

    /// Persists a bot definition to SQLite (`bots` table) and updates the live cache.
    pub async fn save_bot(&self, template: &AgentTemplate) -> Result<()> {
        let mut saved = template.clone();
        let mut create = false;
        if uuid::Uuid::try_parse(&saved.id).is_err() {
            // Low-level callers may supply an unpersisted definition.
            let selector = saved.id.clone();
            saved.is_main = selector == MAIN_BOT_SLUG;
            saved.slug = selector.clone();
            let current = if let Some(pool) = &self.pool {
                sqlx::query_scalar("SELECT id FROM bots WHERE slug=?")
                    .bind(&selector)
                    .fetch_optional(pool.as_ref())
                    .await?
            } else {
                self.get(&selector).map(|b| b.id)
            };
            create = current.is_none();
            saved.id = current.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        }
        self.save_bot_inner(&saved, false, create).await
    }

    /// A slow intent check must never redirect a profile edit to a replacement
    /// account, restore a deleted bot or overwrite an intervening change.
    pub(crate) async fn save_reviewed_update(
        &self,
        template: &AgentTemplate,
        reviewed: &[PeerIdentity],
    ) -> Result<()> {
        Self::validate_name(&template.id)?;
        if !reviewed.iter().any(|bot| bot.id == template.id) {
            return Err(AppError::Validation("Expected a reviewed peer ID".into()));
        }
        let _mutation = self.mutation_lock.lock().await;
        let pool = self
            .pool
            .as_deref()
            .ok_or_else(|| AppError::Agent("Bot roster unavailable".into()))?;
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        PeerIdentity::verify(&mut tx, reviewed).await?;
        let avatar_json = template
            .avatar
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| AppError::Agent(format!("avatar json for {}: {e}", template.id)))?;
        write_bot(&mut tx, template, avatar_json.as_deref(), false).await?;
        tx.commit().await?;
        self.bots
            .write()
            .expect("bots lock poisoned")
            .insert(template.id.clone(), template.clone());
        Ok(())
    }

    /// Rechecks the authoritative roster while holding SQLite's write lock before
    /// assigning an avatar to a new bot. Existing IDs retain their saved avatar.
    pub async fn save_bot_inner(
        &self,
        template: &AgentTemplate,
        allocate: bool,
        create: bool,
    ) -> Result<()> {
        Self::validate_name(&template.id)?;
        let _mutation = self.mutation_lock.lock().await;
        let previous = self.get(&template.id);
        if let Some(conflict) = self
            .get(&template.slug)
            .filter(|b| b.id != template.id && b.id != MAIN_BOT_SLUG)
        {
            return Err(AppError::Conflict(format!(
                "bot slug already in use: {}",
                conflict.slug
            )));
        }
        if create && previous.is_some() {
            return Err(AppError::Conflict(format!(
                "a bot with id {:?} already exists",
                template.id
            )));
        }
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
                let existing = roster.iter().find(|(id, _)| id == &template.id);
                let avatar_json = if let Some((_, raw)) = existing {
                    saved.avatar = raw
                        .as_deref()
                        .and_then(|raw| serde_json::from_str(raw).ok());
                    raw.clone()
                } else {
                    let avatars: Vec<(String, Option<BotAvatarSpec>)> = roster
                        .into_iter()
                        .map(|(id, raw)| {
                            (
                                id,
                                raw.as_deref()
                                    .and_then(|raw| serde_json::from_str(raw).ok()),
                            )
                        })
                        .collect();
                    let refs: Vec<_> = avatars
                        .iter()
                        .map(|(id, avatar)| (id.as_str(), avatar.as_ref()))
                        .collect();
                    saved.avatar = Some(default_avatar_for_roster(&saved.id, &refs));
                    saved
                        .avatar
                        .as_ref()
                        .map(serde_json::to_string)
                        .transpose()
                        .map_err(|e| {
                            AppError::Agent(format!("avatar json for {}: {e}", saved.id))
                        })?
                };
                write_bot(&mut tx, &saved, avatar_json.as_deref(), create).await?;
                tx.commit().await?;
            } else {
                let avatar_json = saved
                    .avatar
                    .as_ref()
                    .and_then(|avatar| serde_json::to_string(avatar).ok());
                let mut connection = pool.acquire().await?;
                write_bot(&mut connection, &saved, avatar_json.as_deref(), create).await?;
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
                    if let Err(error) = crate::memory::dream_hooks::mark_bot_model_changed(
                        pool.as_ref(),
                        &saved.id,
                        new_model,
                    )
                    .await
                    {
                        tracing::warn!(bot = %saved.id, %error, "could not mark SIM entries stale after model change");
                    }
                }
            }
        }

        self.bots
            .write()
            .expect("bots lock poisoned")
            .insert(saved.id.clone(), saved);
        Ok(())
    }

    /// Saves a bot into the live in-memory map (used by synchronous unit tests without a DB pool).
    pub fn save(&self, template: &AgentTemplate) -> Result<PathBuf> {
        Self::validate_name(&template.id)?;
        self.bots
            .write()
            .expect("bots lock poisoned")
            .insert(template.id.clone(), template.clone());
        Ok(self.agents_dir.join(&template.id))
    }

    /// Deletes a bot from SQLite (`bots` table), removes it from cache, and deletes its workspace folder.
    pub async fn delete_bot(&self, name: &str) -> Result<()> {
        self.delete_bots(&[self.resolve(name)?]).await
    }

    /// Deletes exact bot IDs after validating the entire list against the authoritative roster.
    pub async fn delete_bots(&self, names: &[String]) -> Result<()> {
        self.delete_with_roster(names, None).await
    }

    pub(crate) async fn delete_with_roster(
        &self,
        names: &[String],
        reviewed: Option<&[PeerIdentity]>,
    ) -> Result<()> {
        if names.is_empty() {
            return Err(AppError::Validation(
                "at least one bot id is required".into(),
            ));
        }
        let mut unique = std::collections::BTreeSet::new();
        for name in names {
            self.validate_deletable(name)?;
            unique.insert(name.as_str());
        }
        let _mutation = self.mutation_lock.lock().await;
        if let Some(pool) = &self.pool {
            let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
            if let Some(reviewed) = reviewed {
                PeerIdentity::verify(&mut tx, reviewed).await?;
            }
            for name in &unique {
                let exists: bool =
                    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM bots WHERE id = ?)")
                        .bind(name)
                        .fetch_one(&mut *tx)
                        .await?;
                if !exists {
                    return Err(AppError::NotFound(format!("unknown agent: {name}")));
                }
            }
            for name in &unique {
                let subordinates: Vec<String> =
                    sqlx::query_scalar("SELECT id FROM bots WHERE reports_to = ?")
                        .bind(name)
                        .fetch_all(&mut *tx)
                        .await?;
                // Preserve shared group/channel and inter-bot history while removing private 1-1 chats and retiring active bindings for this UUID.
                for statement in [
                    "DELETE FROM conversations
                     WHERE id = 'desktop-peer:' || ?1
                        OR (id = ?1 AND kind = 'agent' AND source = 'agent')
                        OR (source = 'telegram_dm' AND substr(id, 1, length('telegram-dm:' || ?1 || ':')) = 'telegram-dm:' || ?1 || ':')
                        OR id = 'inbox-' || ?1
                        OR (substr(id, 1, length('inbox-' || ?1 || '@')) = 'inbox-' || ?1 || '@'
                            AND instr(id, '@channel-') = 0)",
                    "UPDATE bots SET reports_to=NULL WHERE reports_to=?",
                    "DELETE FROM auto_pause WHERE item_kind='agent' AND item_id=?",
                    "UPDATE routines SET enabled=0, next_run_at=NULL WHERE agent_id=? AND enabled=1",
                    "UPDATE event_triggers SET enabled=0 WHERE target_bot_id=? AND enabled=1",
                    "UPDATE task_follow_ups SET status='cancelled', generation=generation+1, updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE chat_id='desktop-peer:' || ? AND status IN ('active','paused','waiting_input')",
                    "UPDATE pinned_instructions SET removed_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'), updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
                     WHERE scope_owner=? AND removed_at IS NULL AND superseded_by IS NULL",
                    "INSERT INTO bot_notes (bot_id,version,text,source,created_at)
                     SELECT bot_id,version+1,'','operator',strftime('%Y-%m-%dT%H:%M:%fZ','now')
                     FROM bot_notes WHERE bot_id=? ORDER BY version DESC LIMIT 1",
                ] {
                    sqlx::query(statement).bind(name).execute(&mut *tx).await?;
                }
                sqlx::query("DELETE FROM bots WHERE id = ?")
                    .bind(name)
                    .execute(&mut *tx)
                    .await?;
                rushdino_context::delete_node_in(&mut tx, &rushdino_context::bot_node_id(name))
                    .await?;
                for sub_id in subordinates {
                    rushdino_context::sync_bot_by_id_in(&mut tx, &sub_id).await?;
                }
            }
            tx.commit().await?;
        } else {
            let bots = self.bots.read().expect("bots lock poisoned");
            for name in &unique {
                if !bots.contains_key(*name) {
                    return Err(AppError::NotFound(format!("unknown agent: {name}")));
                }
            }
        }
        let hook = self
            .deletion_hook
            .read()
            .expect("deletion hook lock poisoned")
            .clone();
        let mut failure = None;
        for name in unique {
            if let Some(pool) = &self.pool {
                if let Err(error) = crate::agent_message_store::AgentMessageStore::new(pool.clone())
                    .fail_undelivered_for_agent(name, "recipient bot was deleted")
                    .await
                {
                    failure.get_or_insert(error);
                }
            }
            if let Err(error) = self.remove_cached_and_workspace(name) {
                failure.get_or_insert(error);
            }
            if let Some(hook) = &hook {
                if let Err(error) = hook(name.to_owned()).await {
                    failure.get_or_insert(error);
                }
            }
        }
        match failure {
            Some(error) => Err(AppError::Agent(format!(
                "bot definitions were already removed, but cleanup failed: {error}"
            ))),
            None => Ok(()),
        }
    }

    fn validate_deletable(&self, name: &str) -> Result<()> {
        Self::validate_name(name)?;
        if self.is_main(name) {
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

#[cfg(test)]
mod deletion_tests {
    use super::*;
    use std::sync::Arc;

    #[tokio::test]
    async fn batch_validation_precedes_all_deletion_and_hook_calls() {
        let home = tempfile::tempdir().unwrap();
        let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
        let manager = AgentManager::with_pool(pool.clone(), home.path().to_owned());
        manager.hydrate().await.unwrap();
        let mut ids = Vec::new();
        for name in ["one", "two"] {
            let mut bot = default_main_template();
            bot.id = name.into();
            manager.save_bot(&bot).await.unwrap();
            let id = manager.resolve(name).unwrap();
            fs::create_dir(home.path().join(&id)).unwrap();
            ids.push(id);
        }
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured = calls.clone();
        manager.set_deletion_hook(Arc::new(move |name| {
            captured.lock().unwrap().push(name);
            Box::pin(async { Ok(()) })
        }));
        assert!(manager.delete_bots(&[]).await.is_err());
        for invalid in ["missing", "main", "../outside"] {
            assert!(manager
                .delete_bots(&[ids[0].clone(), invalid.into()])
                .await
                .is_err());
            assert!(manager.get("one").is_some());
            assert!(home.path().join(&ids[0]).exists());
            assert!(calls.lock().unwrap().is_empty());
        }
        manager.delete_bots(&ids).await.unwrap();
        assert!(manager.get("one").is_none());
        assert!(!home.path().join(&ids[0]).exists());
        ids.sort();
        assert_eq!(*calls.lock().unwrap(), ids);
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM bots WHERE slug IN ('one','two')")
                .fetch_one(pool.as_ref())
                .await
                .unwrap();
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn reusing_a_slug_does_not_inherit_old_authority_or_pending_deletion() {
        let home = tempfile::tempdir().unwrap();
        let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
        let manager = AgentManager::with_pool(pool.clone(), home.path().to_owned());
        let mut pm = default_main_template();
        pm.id = "pm".into();
        manager.save_bot(&pm).await.unwrap();
        let original = manager.get("pm").unwrap();
        let old_id = &original.id;
        sqlx::query("INSERT INTO bots(id,slug,reports_to) VALUES(?, 'dev',?)")
            .bind(uuid::Uuid::new_v4().to_string())
            .bind(old_id)
            .execute(pool.as_ref())
            .await
            .unwrap();
        sqlx::query("INSERT INTO routines(id,agent_id,name,prompt,created_at,updated_at) VALUES('r',?,'name','task','now','now')").bind(old_id).execute(pool.as_ref()).await.unwrap();
        let notes = crate::agent_task_memory::AgentTaskMemory::new(pool.clone());
        notes
            .save_bot_memory(old_id, "Old role", "self")
            .await
            .unwrap();
        let snapshot = PeerIdentity::roster(pool.as_ref()).await.unwrap();
        manager.delete_bot("pm").await.unwrap();
        assert!(matches!(
            manager.save_bot(&original).await,
            Err(AppError::Conflict(_))
        ));
        assert!(manager.get(old_id).is_none());
        manager.save_bot(&pm).await.unwrap();
        let mut replacement = original.clone();
        assert_ne!(manager.resolve("pm").unwrap(), *old_id);
        assert!(manager.get_by_id("pm").is_none());
        assert!(manager.get_by_id(old_id).is_none());
        replacement.description = "Edit authorized for the previous account".to_owned();
        let edit = manager.save_reviewed_update(&replacement, &snapshot).await;
        assert!(matches!(edit, Err(AppError::Conflict(_))));
        assert_eq!(manager.get("pm").unwrap().description, pm.description);
        let err = manager
            .delete_with_roster(std::slice::from_ref(old_id), Some(&snapshot))
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::Conflict(_)));
        assert!(manager.get("pm").is_some());
        let parent: Option<String> =
            sqlx::query_scalar("SELECT reports_to FROM bots WHERE slug='dev'")
                .fetch_one(pool.as_ref())
                .await
                .unwrap();
        assert!(parent.is_none());
        let enabled: bool = sqlx::query_scalar("SELECT enabled FROM routines WHERE id='r'")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
        assert!(!enabled);
        assert_eq!(
            notes.current_seat_note(old_id).await.unwrap().unwrap().text,
            ""
        );
    }

    #[tokio::test]
    async fn choosing_an_avatar_cannot_overwrite_a_bot_missing_from_the_local_cache() {
        let home = tempfile::tempdir().unwrap();
        let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
        let manager = AgentManager::with_pool(pool.clone(), home.path().to_owned());
        sqlx::query("INSERT INTO bots(id, slug, rules) VALUES (?, 'reviewer', 'Original duties')")
            .bind(uuid::Uuid::new_v4().to_string())
            .execute(pool.as_ref())
            .await
            .unwrap();
        let request = crate::team_ops::PersistTeammateInput {
            name: "reviewer".into(),
            create: true,
            avatar: Some(default_avatar_for_roster("reviewer", &[])),
            rules: Some("Replacement duties".into()),
            ..Default::default()
        };
        let result = crate::team_ops::persist_teammate_async(&manager, request).await;
        assert!(matches!(result, Err(AppError::Conflict(_))));
        manager.hydrate().await.unwrap();
        assert_eq!(
            manager.get("reviewer").unwrap().rules.as_deref(),
            Some("Original duties")
        );
    }

    #[tokio::test]
    async fn recreation_waits_for_deletion_cleanup_across_clones() {
        let home = tempfile::tempdir().unwrap();
        let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
        let manager = AgentManager::with_pool(pool.clone(), home.path().to_owned());
        let mut bot = default_main_template();
        bot.id = "peer".into();
        manager.save_bot(&bot).await.unwrap();
        let entered = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let hook_entered = entered.clone();
        let hook_release = release.clone();
        manager.set_deletion_hook(Arc::new(move |_| {
            let entered = hook_entered.clone();
            let release = hook_release.clone();
            Box::pin(async move {
                entered.notify_one();
                release.notified().await;
                Ok(())
            })
        }));
        let deleting = manager.clone();
        let deletion = tokio::spawn(async move { deleting.delete_bot("peer").await });
        entered.notified().await;
        let saving = manager.clone();
        let (started, wait_started) = tokio::sync::oneshot::channel();
        let mut save = tokio::spawn(async move {
            let _ = started.send(());
            bot.slug = "peer".into();
            bot.is_main = false;
            bot.id = uuid::Uuid::new_v4().to_string();
            saving.save_bot_inner(&bot, true, true).await
        });
        wait_started.await.unwrap();
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(50), &mut save)
                .await
                .is_err()
        );
        release.notify_one();
        deletion.await.unwrap().unwrap();
        save.await.unwrap().unwrap();
        assert!(manager.get("peer").is_some());
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bots WHERE slug='peer'")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
        assert_eq!(count, 1);
    }

    #[tokio::test]
    async fn cleanup_failure_reports_that_definitions_were_removed() {
        let home = tempfile::tempdir().unwrap();
        let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
        let manager = AgentManager::with_pool(pool.clone(), home.path().to_owned());
        let mut bot = default_main_template();
        bot.id = "peer".into();
        manager.save_bot(&bot).await.unwrap();
        manager.set_deletion_hook(Arc::new(|_| {
            Box::pin(async { Err(AppError::Agent("fixture cleanup failure".into())) })
        }));
        let error = manager.delete_bot("peer").await.unwrap_err().to_string();
        assert!(error.contains("already removed"));
        assert!(error.contains("fixture cleanup failure"));
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bots WHERE slug='peer'")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn deleting_a_bot_removes_private_one_on_one_history_and_keeps_shared_history() {
        let home = tempfile::tempdir().unwrap();
        let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
        let manager = AgentManager::with_pool(pool.clone(), home.path().to_owned());
        manager.hydrate().await.unwrap();

        for name in ["peer", "other"] {
            let mut bot = default_main_template();
            bot.id = name.into();
            manager.save_bot(&bot).await.unwrap();
        }
        let peer_id = manager.resolve("peer").unwrap();
        let other_id = manager.resolve("other").unwrap();

        let peer_desktop = format!("desktop-peer:{peer_id}");
        let peer_tg = format!("telegram-dm:{peer_id}:123:456");
        let peer_agent = peer_id.clone();
        let peer_inbox = format!("inbox-{peer_id}");
        let peer_inbox_desktop = format!("inbox-{peer_id}@desktop");
        let peer_inbox_tg = format!("inbox-{peer_id}@telegram-dm:{peer_id}:123:456");
        let peer_channel_inbox = format!("inbox-{peer_id}@channel-shared");
        let shared_channel = "channel-shared".to_owned();
        let other_desktop = format!("desktop-peer:{other_id}");
        let other_tg = format!("telegram-dm:{other_id}:123:456");
        let other_inbox = format!("inbox-{other_id}");
        let other_inbox_desktop = format!("inbox-{other_id}@desktop");

        for (conv_id, kind, source, msg_id) in [
            (&peer_desktop, "user", "desktop_peer", "msg-peer-desktop"),
            (&peer_tg, "user", "telegram_dm", "msg-peer-tg"),
            (&peer_agent, "agent", "agent", "msg-peer-agent"),
            (&peer_inbox, "agent", "desktop_peer", "msg-peer-inbox"),
            (
                &peer_inbox_desktop,
                "agent",
                "desktop_peer",
                "msg-peer-inbox-desktop",
            ),
            (&peer_inbox_tg, "agent", "telegram_dm", "msg-peer-inbox-tg"),
            (
                &peer_channel_inbox,
                "agent",
                "channel",
                "msg-peer-channel-inbox",
            ),
            (&shared_channel, "user", "channel", "msg-shared-channel"),
            (&other_desktop, "user", "desktop_peer", "msg-other-desktop"),
            (&other_tg, "user", "telegram_dm", "msg-other-tg"),
            (&other_inbox, "agent", "desktop_peer", "msg-other-inbox"),
            (
                &other_inbox_desktop,
                "agent",
                "desktop_peer",
                "msg-other-inbox-desktop",
            ),
        ] {
            sqlx::query(
                "INSERT INTO conversations (id, title, kind, owner_id, source, created_at, updated_at)
                 VALUES (?1, ?1, ?2, 'local', ?3, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            )
            .bind(conv_id)
            .bind(kind)
            .bind(source)
            .execute(pool.as_ref())
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO messages (id, conversation_id, role, content, created_at)
                 VALUES (?1, ?2, 'user', 'hello', '2026-01-01T00:00:00Z')",
            )
            .bind(msg_id)
            .bind(conv_id)
            .execute(pool.as_ref())
            .await
            .unwrap();
        }

        sqlx::query(
            "INSERT INTO dream_judge_retries (stage, item_key, last_dream)
             VALUES ('gather', 'msg-peer-inbox-desktop', 'dream-1')",
        )
        .execute(pool.as_ref())
        .await
        .unwrap();

        sqlx::query(
            "INSERT INTO bot_messages (id, from_agent, to_agent, content, state, created_at, kind)
             VALUES ('interbot-1', ?1, ?2, 'handoff', 'completed', '2026-01-01T00:00:00Z', 'request')",
        )
        .bind(&other_id)
        .bind(&peer_id)
        .execute(pool.as_ref())
        .await
        .unwrap();

        manager.delete_bot("peer").await.unwrap();

        for removed in [
            &peer_desktop,
            &peer_tg,
            &peer_agent,
            &peer_inbox,
            &peer_inbox_desktop,
            &peer_inbox_tg,
        ] {
            let conv_count: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM conversations WHERE id = ?1")
                    .bind(removed)
                    .fetch_one(pool.as_ref())
                    .await
                    .unwrap();
            assert_eq!(
                conv_count, 0,
                "expected {removed} conversation to be deleted"
            );
            let msg_count: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE conversation_id = ?1")
                    .bind(removed)
                    .fetch_one(pool.as_ref())
                    .await
                    .unwrap();
            assert_eq!(msg_count, 0, "expected {removed} messages to be deleted");
        }

        let retry_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM dream_judge_retries WHERE stage='gather' AND item_key='msg-peer-inbox-desktop'",
        )
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
        assert_eq!(retry_count, 0);

        for kept in [
            &peer_channel_inbox,
            &shared_channel,
            &other_desktop,
            &other_tg,
            &other_inbox,
            &other_inbox_desktop,
        ] {
            let conv_count: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM conversations WHERE id = ?1")
                    .bind(kept)
                    .fetch_one(pool.as_ref())
                    .await
                    .unwrap();
            assert_eq!(conv_count, 1, "expected {kept} conversation to be kept");
            let msg_count: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE conversation_id = ?1")
                    .bind(kept)
                    .fetch_one(pool.as_ref())
                    .await
                    .unwrap();
            assert_eq!(msg_count, 1, "expected {kept} messages to be kept");
        }

        let agent_msg_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM bot_messages WHERE id = 'interbot-1'")
                .fetch_one(pool.as_ref())
                .await
                .unwrap();
        assert_eq!(agent_msg_count, 1);
    }
}
