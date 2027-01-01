//! Concrete SQLite + filesystem manager for built-in/local plugins, skills, and Rust tool bundles.
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

use chrono::Utc;
use rushdino_common::{AppError, Result, db};
use sqlx::{Row, SqlitePool};

use super::{
    builtin::{CORE_SKILLS, PLUGINS, find_core_skill, find_plugin, is_bundled},
    manifest::{PluginManifest, is_valid_id},
    skills,
    types::{NewSkill, PluginContext, PluginRecord, SkillRecord, ToolRegistrar},
};
use crate::tool_registry::ToolRegistry;

/// Authoritative manager for plugin installation/activation, aggregated skills, and runtime tools.
#[derive(Clone)]
pub struct PluginManager {
    pool: SqlitePool,
    skills_dir: PathBuf,
    plugins_dir: PathBuf,
    registrars: Arc<RwLock<HashMap<&'static str, ToolRegistrar>>>,
}

impl PluginManager {
    pub async fn new(
        pool: SqlitePool,
        skills_dir: impl Into<PathBuf>,
        plugins_dir: impl Into<PathBuf>,
    ) -> Result<Self> {
        db::run_migrations(&pool).await?;
        let now = Utc::now().to_rfc3339();
        for plugin in PLUGINS.iter().filter(|p| p.default_enabled) {
            sqlx::query(
                "INSERT OR IGNORE INTO plugins (id, enabled, installed_at) VALUES (?1, 1, ?2)",
            )
            .bind(plugin.id)
            .bind(&now)
            .execute(&pool)
            .await?;
        }
        Ok(Self {
            pool,
            skills_dir: skills_dir.into(),
            plugins_dir: plugins_dir.into(),
            registrars: Arc::new(RwLock::new(HashMap::new())),
        })
    }

    /// Attaches a concrete Rust tool registrar function to `plugin_id` (invoked only when enabled).
    pub fn attach_tools(&self, plugin_id: &'static str, registrar: ToolRegistrar) {
        self.registrars
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(plugin_id, registrar);
    }

    /// Lists all built-in and local plugins along with their installed/enabled status.
    pub async fn list_plugins(&self) -> Result<Vec<PluginRecord>> {
        let states = self.load_states().await?;
        let mut records = Vec::new();
        let mut seen = HashSet::new();

        for plugin in PLUGINS {
            let state = states.get(plugin.id);
            let installed = state.is_some();
            let enabled = state.is_some_and(|(en, _)| *en);
            let installed_at = state.map(|(_, at)| at.clone());
            seen.insert(plugin.id.to_owned());
            records.push(PluginRecord {
                id: plugin.id.to_owned(),
                name: plugin.name.to_owned(),
                version: plugin.version.to_owned(),
                description: plugin.description.to_owned(),
                category: plugin.category.to_owned(),
                source: "builtin".to_owned(),
                built_in: true,
                default_enabled: plugin.default_enabled,
                tools: plugin.tools.iter().map(|s| (*s).to_owned()).collect(),
                views: plugin.views.iter().map(|s| (*s).to_owned()).collect(),
                installed,
                enabled,
                skills: plugin.skills.iter().map(|s| (*s).to_owned()).collect(),
                connector_count: 0,
                installed_at,
            });
        }

        for (manifest, _dir) in self.discover_local_plugins() {
            if !seen.insert(manifest.id.clone()) {
                continue;
            }
            let state = states.get(&manifest.id);
            records.push(PluginRecord {
                id: manifest.id,
                name: manifest.name,
                version: manifest.version,
                description: manifest.description,
                category: manifest.category,
                source: "local".to_owned(),
                built_in: false,
                default_enabled: false,
                tools: Vec::new(),
                views: Vec::new(),
                installed: state.is_some(),
                enabled: state.is_some_and(|(en, _)| *en),
                skills: manifest.skills,
                connector_count: manifest.connectors.len(),
                installed_at: state.map(|(_, at)| at.clone()),
            });
        }

        records.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(records)
    }

    /// Installs and enables a built-in or local plugin by `id`.
    pub async fn install(&self, id: &str) -> Result<PluginRecord> {
        let id = id.trim();
        self.ensure_plugin_exists(id)?;
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO plugins (id, enabled, installed_at)
             VALUES (?1, 1, ?2)
             ON CONFLICT(id) DO UPDATE SET enabled = 1",
        )
        .bind(id)
        .bind(&now)
        .execute(&self.pool)
        .await?;
        self.find_plugin_record(id).await
    }

    /// Enables or disables a plugin (installing its state row if not yet recorded).
    pub async fn set_enabled(&self, id: &str, enabled: bool) -> Result<PluginRecord> {
        let id = id.trim();
        self.ensure_plugin_exists(id)?;
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO plugins (id, enabled, installed_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET enabled = excluded.enabled",
        )
        .bind(id)
        .bind(i64::from(enabled))
        .bind(&now)
        .execute(&self.pool)
        .await?;
        self.find_plugin_record(id).await
    }

    /// Uninstalls a plugin, removing its active state so its skills and tools disappear.
    pub async fn uninstall(&self, id: &str) -> Result<()> {
        let id = id.trim();
        self.ensure_plugin_exists(id)?;
        sqlx::query("DELETE FROM plugins WHERE id = ?1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Registers runtime Rust tools for every currently installed & enabled plugin.
    pub async fn register_enabled_tools(
        &self,
        registry: &mut ToolRegistry,
        ctx: &PluginContext,
    ) -> Result<()> {
        let enabled = self.enabled_plugin_ids().await?;
        let fns: Vec<ToolRegistrar> = {
            let guard = self.registrars.read().unwrap_or_else(|e| e.into_inner());
            enabled
                .iter()
                .filter_map(|id| guard.get(id.as_str()).copied())
                .collect()
        };
        for register in fns {
            register(registry, ctx);
        }
        Ok(())
    }

    /// Lists all active skills (embedded core skills + user standalone skills + skills of enabled plugins).
    pub async fn list_skills(&self) -> Result<Vec<SkillRecord>> {
        let enabled = self.enabled_plugin_ids().await?;
        let mut all = Vec::new();
        let mut seen = HashSet::new();

        for core in CORE_SKILLS {
            if let Some(record) = skills::load_builtin_core_skill(core) {
                seen.insert(record.name.clone());
                all.push(record);
            }
        }

        for record in skills::load_skills_from_dir(&self.skills_dir, None, is_bundled) {
            if seen.insert(record.name.clone()) {
                all.push(record);
            }
        }

        for plugin in PLUGINS {
            if enabled.contains(plugin.id) {
                for record in skills::load_builtin_plugin_skills(plugin) {
                    if seen.insert(record.name.clone()) {
                        all.push(record);
                    }
                }
            }
        }
        for (manifest, dir) in self.discover_local_plugins() {
            if enabled.contains(&manifest.id) {
                for record in
                    skills::load_skills_from_dir(&dir.join("skills"), Some(&manifest.id), |_| false)
                {
                    if seen.insert(record.name.clone()) {
                        all.push(record);
                    }
                }
            }
        }

        all.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(all)
    }

    /// Searches active skills by keyword across name, tags, description, and category.
    pub async fn search_skills(&self, query: &str, limit: usize) -> Result<Vec<SkillRecord>> {
        let all = self.list_skills().await?;
        Ok(skills::search_skills(all, query, limit.max(1)))
    }

    /// Returns metadata and instructions for one active skill by exact `name`.
    pub async fn get_skill(&self, name: &str) -> Result<SkillRecord> {
        let target = name.trim();
        self.list_skills()
            .await?
            .into_iter()
            .find(|s| s.name == target)
            .ok_or_else(|| AppError::NotFound(format!("skill '{target}' not found")))
    }

    /// Loads `SKILL.md` (or a safe relative `file` such as `references/guide.md`) for an active skill.
    pub async fn load_skill(&self, name: &str, file: Option<&str>) -> Result<String> {
        let skill = self.get_skill(name).await?;
        if let Some(plugin_id) = skill.plugin_id.as_deref()
            && let Some(builtin_plugin) = find_plugin(plugin_id)
        {
            return skills::read_builtin_skill_file(builtin_plugin, &skill.name, file);
        }
        if skill.plugin_id.is_none()
            && let Some(core_skill) = find_core_skill(&skill.name)
        {
            return skills::read_builtin_core_skill_file(core_skill, file);
        }
        skills::read_disk_skill_file(Path::new(&skill.path), file)
    }

    /// Creates or updates a standalone user skill, refusing to overwrite built-in or plugin skills.
    pub async fn save_user_skill(&self, input: NewSkill) -> Result<SkillRecord> {
        let clean_name = skills::validate_skill_name(&input.name)?;
        self.ensure_mutable_user_skill(&clean_name)?;
        skills::save_user_skill(&self.skills_dir, input)
    }

    /// Deletes a standalone user skill, refusing to delete built-in or plugin skills.
    pub async fn delete_user_skill(&self, name: &str) -> Result<()> {
        let clean_name = skills::validate_skill_name(name)?;
        self.ensure_mutable_user_skill(&clean_name)?;
        skills::delete_user_skill(&self.skills_dir, &clean_name)
    }

    fn ensure_mutable_user_skill(&self, name: &str) -> Result<()> {
        if is_bundled(name) {
            return Err(AppError::Validation(format!(
                "cannot modify or delete built-in skill '{name}'"
            )));
        }
        if PLUGINS.iter().any(|p| p.skills.contains(&name)) {
            return Err(AppError::Validation(format!(
                "cannot modify or delete plugin-owned skill '{name}'"
            )));
        }
        if self
            .discover_local_plugins()
            .iter()
            .any(|(m, _)| m.skills.iter().any(|s| s == name))
        {
            return Err(AppError::Validation(format!(
                "cannot modify or delete plugin-owned skill '{name}'"
            )));
        }
        Ok(())
    }

    fn ensure_plugin_exists(&self, id: &str) -> Result<()> {
        if find_plugin(id).is_some()
            || self
                .discover_local_plugins()
                .iter()
                .any(|(m, _)| m.id == id)
        {
            return Ok(());
        }
        Err(AppError::NotFound(format!("plugin '{id}' not found")))
    }

    async fn find_plugin_record(&self, id: &str) -> Result<PluginRecord> {
        self.list_plugins()
            .await?
            .into_iter()
            .find(|p| p.id == id)
            .ok_or_else(|| AppError::NotFound(format!("plugin '{id}' not found")))
    }

    async fn load_states(&self) -> Result<HashMap<String, (bool, String)>> {
        let rows = sqlx::query("SELECT id, enabled, installed_at FROM plugins")
            .fetch_all(&self.pool)
            .await?;
        let mut map = HashMap::with_capacity(rows.len());
        for row in rows {
            let id: String = row.try_get("id")?;
            let enabled: i64 = row.try_get("enabled")?;
            let installed_at: String = row.try_get("installed_at")?;
            map.insert(id, (enabled != 0, installed_at));
        }
        Ok(map)
    }

    async fn enabled_plugin_ids(&self) -> Result<HashSet<String>> {
        let rows = sqlx::query("SELECT id FROM plugins WHERE enabled = 1")
            .fetch_all(&self.pool)
            .await?;
        let mut set = HashSet::with_capacity(rows.len());
        for row in rows {
            set.insert(row.try_get("id")?);
        }
        Ok(set)
    }

    fn discover_local_plugins(&self) -> Vec<(PluginManifest, PathBuf)> {
        let Ok(entries) = fs::read_dir(&self.plugins_dir) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for entry in entries.flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let Some(dir_name) = dir.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let manifest_path = dir.join("plugin.json");
            let Ok(raw) = fs::read_to_string(&manifest_path) else {
                continue;
            };
            if let Ok(manifest) = serde_json::from_str::<PluginManifest>(&raw)
                && is_valid_id(&manifest.id)
                && manifest.id == dir_name
                && find_plugin(&manifest.id).is_none()
            {
                out.push((manifest, dir));
            }
        }
        out
    }
}
