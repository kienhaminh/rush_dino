//! Plugin catalog, installation (official catalog or local directory), enable/disable, and removal.

use std::{
    collections::HashMap,
    fs,
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sqlx::Row;

use rushdino_common::plugins::{find_plugin, PluginManifest, PLUGINS};
use rushdino_common::{AppError, Result};

use crate::state::AppState;

const DISABLED_MARKER: &str = ".disabled";
const MAX_PLUGIN_FILE_BYTES: u64 = 512 * 1024;
const MAX_PLUGIN_FILES: usize = 200;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginRecord {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub category: String,
    pub source: String,
    pub official: bool,
    pub installed: bool,
    pub enabled: bool,
    pub skills: Vec<String>,
    pub connector_count: usize,
    pub bot_template_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installed_at: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginsListResponse {
    pub items: Vec<PluginRecord>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InstallPluginRequest {
    /// Official catalog plugin ID (e.g. `software-factory`, `design-studio`).
    #[serde(default)]
    pub id: Option<String>,
    /// Local filesystem path to a plugin directory containing `plugin.json`.
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdatePluginRequest {
    pub enabled: bool,
}

struct InstalledRow {
    id: String,
    name: String,
    version: String,
    description: String,
    source: String,
    enabled: bool,
    manifest_json: String,
    installed_at: String,
}

fn plugins_root(state: &AppState) -> PathBuf {
    state.config().data_dir.join("plugins")
}

fn validate_plugin_id(id: &str) -> Result<()> {
    rushdino_common::skill_format::validate_name(id)
        .map_err(|_| AppError::Validation(format!("invalid plugin id: {id:?}")))
}

fn is_safe_relative(rel: &Path) -> bool {
    !rel.as_os_str().is_empty()
        && rel
            .components()
            .all(|comp| matches!(comp, Component::Normal(_)))
}

fn invalidate_skills_cache(state: &AppState) {
    if let Some(engine) = state.engine_opt() {
        engine.skill_manager().invalidate_cache();
    }
}

fn sync_disabled_marker(plugin_dir: &Path, enabled: bool) -> Result<()> {
    let marker = plugin_dir.join(DISABLED_MARKER);
    if enabled {
        if marker.exists() {
            fs::remove_file(marker)?;
        }
    } else {
        fs::create_dir_all(plugin_dir)?;
        fs::write(marker, b"")?;
    }
    Ok(())
}

async fn fetch_installed_rows(state: &AppState) -> Result<HashMap<String, InstalledRow>> {
    let rows = sqlx::query(
        "SELECT id, name, version, description, source, enabled, manifest_json, installed_at \
         FROM installed_plugins ORDER BY id ASC",
    )
    .fetch_all(state.pool().as_ref())
    .await?;
    let mut map = HashMap::new();
    for row in rows {
        let id: String = row.try_get("id")?;
        map.insert(
            id.clone(),
            InstalledRow {
                id,
                name: row.try_get("name")?,
                version: row.try_get("version")?,
                description: row.try_get("description")?,
                source: row.try_get("source")?,
                enabled: row.try_get::<i64, _>("enabled")? != 0,
                manifest_json: row.try_get("manifest_json")?,
                installed_at: row.try_get("installed_at")?,
            },
        );
    }
    Ok(map)
}

fn record_from_installed(row: InstalledRow, official: bool) -> PluginRecord {
    let manifest: Option<PluginManifest> = serde_json::from_str(&row.manifest_json).ok();
    let category = manifest
        .as_ref()
        .map(|m| m.category.clone())
        .unwrap_or_default();
    let skills = manifest
        .as_ref()
        .map(|m| m.skills.clone())
        .unwrap_or_default();
    let connector_count = manifest.as_ref().map_or(0, |m| m.connectors.len());
    let bot_template_count = manifest.as_ref().map_or(0, |m| m.bot_templates.len());
    PluginRecord {
        id: row.id,
        name: row.name,
        version: row.version,
        description: row.description,
        category,
        source: row.source,
        official,
        installed: true,
        enabled: row.enabled,
        skills,
        connector_count,
        bot_template_count,
        installed_at: Some(row.installed_at),
    }
}

pub(crate) async fn list_plugins(state: &AppState) -> Result<PluginsListResponse> {
    let mut installed = fetch_installed_rows(state).await?;
    let mut items = Vec::new();

    for catalog in PLUGINS {
        if let Some(row) = installed.remove(catalog.id) {
            items.push(record_from_installed(row, true));
        } else {
            let manifest: Option<PluginManifest> = serde_json::from_str(catalog.manifest_json).ok();
            items.push(PluginRecord {
                id: catalog.id.to_owned(),
                name: catalog.name.to_owned(),
                version: catalog.version.to_owned(),
                description: catalog.description.to_owned(),
                category: catalog.category.to_owned(),
                source: "catalog".to_owned(),
                official: true,
                installed: false,
                enabled: false,
                skills: catalog.skills.iter().map(|s| (*s).to_owned()).collect(),
                connector_count: manifest.as_ref().map_or(0, |m| m.connectors.len()),
                bot_template_count: manifest.as_ref().map_or(0, |m| m.bot_templates.len()),
                installed_at: None,
            });
        }
    }

    let mut custom: Vec<InstalledRow> = installed.into_values().collect();
    custom.sort_by(|a, b| a.id.cmp(&b.id));
    for row in custom {
        items.push(record_from_installed(row, false));
    }

    Ok(PluginsListResponse { items })
}

fn write_catalog_plugin_files(
    dest_dir: &Path,
    catalog: &rushdino_common::plugins::CatalogPlugin,
) -> Result<()> {
    if dest_dir.exists() {
        fs::remove_dir_all(dest_dir)?;
    }
    fs::create_dir_all(dest_dir)?;
    for file in catalog.files {
        let rel = Path::new(file.path);
        if !is_safe_relative(rel) {
            return Err(AppError::Validation(format!(
                "unsafe plugin file path: {}",
                file.path
            )));
        }
        let target = dest_dir.join(rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(target, file.contents)?;
    }
    Ok(())
}

fn copy_local_plugin_files(
    src_root: &Path,
    dest_dir: &Path,
    manifest: &PluginManifest,
) -> Result<()> {
    for skill in &manifest.skills {
        rushdino_common::skill_format::validate_name(skill)?;
        let skill_md = src_root.join("skills").join(skill).join("SKILL.md");
        if !skill_md.is_file() {
            return Err(AppError::Validation(format!(
                "plugin {:?} declares missing skill {:?}",
                manifest.id, skill
            )));
        }
    }

    let mut files = Vec::new();
    collect_local_files(src_root, src_root, &mut files)?;
    if files.len() > MAX_PLUGIN_FILES {
        return Err(AppError::Validation(format!(
            "plugin exceeds maximum of {MAX_PLUGIN_FILES} files"
        )));
    }

    if dest_dir.exists() {
        fs::remove_dir_all(dest_dir)?;
    }
    fs::create_dir_all(dest_dir)?;
    for rel in files {
        let src = src_root.join(&rel);
        let meta = fs::symlink_metadata(&src)?;
        if meta.file_type().is_symlink() {
            return Err(AppError::Validation(format!(
                "plugin file cannot be a symlink: {}",
                rel.display()
            )));
        }
        if meta.len() > MAX_PLUGIN_FILE_BYTES {
            return Err(AppError::Validation(format!(
                "plugin file exceeds 512 KiB: {}",
                rel.display()
            )));
        }
        let target = dest_dir.join(&rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(src, target)?;
    }
    Ok(())
}

fn collect_local_files(root: &Path, current: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(current)? {
        let entry = entry?;
        let path = entry.path();
        let file_type = fs::symlink_metadata(&path)?.file_type();
        if file_type.is_symlink() {
            return Err(AppError::Validation(format!(
                "symlinks are not allowed inside plugin directories: {}",
                path.display()
            )));
        }
        if file_type.is_dir() {
            collect_local_files(root, &path, out)?;
        } else if file_type.is_file() {
            let rel = path
                .strip_prefix(root)
                .map_err(|_| AppError::Validation("plugin file escaped root".into()))?;
            if !is_safe_relative(rel) {
                return Err(AppError::Validation(format!(
                    "unsafe plugin relative path: {}",
                    rel.display()
                )));
            }
            out.push(rel.to_path_buf());
            if out.len() > MAX_PLUGIN_FILES {
                return Err(AppError::Validation(format!(
                    "plugin exceeds maximum of {MAX_PLUGIN_FILES} files"
                )));
            }
        }
    }
    Ok(())
}

pub(crate) async fn install_plugin(
    state: &AppState,
    payload: InstallPluginRequest,
) -> Result<PluginRecord> {
    let root = plugins_root(state);
    let (manifest, manifest_json, source, official) = match (
        payload
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        payload
            .path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    ) {
        (Some(id), None) => {
            validate_plugin_id(id)?;
            let catalog = find_plugin(id)
                .ok_or_else(|| AppError::NotFound(format!("unknown catalog plugin: {id}")))?;
            let manifest: PluginManifest = serde_json::from_str(catalog.manifest_json)
                .map_err(|e| AppError::Agent(format!("invalid catalog plugin manifest: {e}")))?;
            let dest = root.join(catalog.id);
            write_catalog_plugin_files(&dest, catalog)?;
            sync_disabled_marker(&dest, true)?;
            (
                manifest,
                catalog.manifest_json.to_owned(),
                "catalog".to_owned(),
                true,
            )
        }
        (None, Some(raw_path)) => {
            let src = PathBuf::from(raw_path);
            let canonical = src
                .canonicalize()
                .map_err(|e| AppError::Validation(format!("cannot read plugin path: {e}")))?;
            let manifest_path = canonical.join("plugin.json");
            let manifest_raw = fs::read_to_string(&manifest_path).map_err(|e| {
                AppError::Validation(format!("missing or unreadable plugin.json: {e}"))
            })?;
            let manifest: PluginManifest = serde_json::from_str(&manifest_raw)
                .map_err(|e| AppError::Validation(format!("invalid plugin.json: {e}")))?;
            validate_plugin_id(&manifest.id)?;
            let dest = root.join(&manifest.id);
            copy_local_plugin_files(&canonical, &dest, &manifest)?;
            sync_disabled_marker(&dest, true)?;
            let source = format!("local:{}", canonical.display());
            let official = find_plugin(&manifest.id).is_some();
            (manifest, manifest_raw, source, official)
        }
        _ => {
            return Err(AppError::Validation(
                "supply either a catalog plugin id or a local directory path".into(),
            ));
        }
    };

    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    sqlx::query(
        "INSERT INTO installed_plugins (id, name, version, description, source, enabled, manifest_json, installed_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?7, ?7) \
         ON CONFLICT(id) DO UPDATE SET \
            name = excluded.name, \
            version = excluded.version, \
            description = excluded.description, \
            source = excluded.source, \
            enabled = 1, \
            manifest_json = excluded.manifest_json, \
            updated_at = excluded.updated_at",
    )
    .bind(&manifest.id)
    .bind(&manifest.name)
    .bind(&manifest.version)
    .bind(&manifest.description)
    .bind(&source)
    .bind(&manifest_json)
    .bind(&now)
    .execute(state.pool().as_ref())
    .await?;

    invalidate_skills_cache(state);
    Ok(PluginRecord {
        id: manifest.id,
        name: manifest.name,
        version: manifest.version,
        description: manifest.description,
        category: manifest.category,
        source,
        official,
        installed: true,
        enabled: true,
        skills: manifest.skills,
        connector_count: manifest.connectors.len(),
        bot_template_count: manifest.bot_templates.len(),
        installed_at: Some(now),
    })
}

pub(crate) async fn update_plugin(
    state: &AppState,
    id: &str,
    payload: UpdatePluginRequest,
) -> Result<PluginRecord> {
    validate_plugin_id(id)?;
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let updated =
        sqlx::query("UPDATE installed_plugins SET enabled = ?1, updated_at = ?2 WHERE id = ?3")
            .bind(i64::from(payload.enabled))
            .bind(&now)
            .bind(id)
            .execute(state.pool().as_ref())
            .await?;
    if updated.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("plugin is not installed: {id}")));
    }

    sync_disabled_marker(&plugins_root(state).join(id), payload.enabled)?;
    invalidate_skills_cache(state);

    let mut installed = fetch_installed_rows(state).await?;
    let row = installed
        .remove(id)
        .ok_or_else(|| AppError::NotFound(format!("plugin is not installed: {id}")))?;
    Ok(record_from_installed(row, find_plugin(id).is_some()))
}

pub(crate) async fn uninstall_plugin(state: &AppState, id: &str) -> Result<()> {
    validate_plugin_id(id)?;
    let deleted = sqlx::query("DELETE FROM installed_plugins WHERE id = ?1")
        .bind(id)
        .execute(state.pool().as_ref())
        .await?;
    if deleted.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("plugin is not installed: {id}")));
    }
    let dir = plugins_root(state).join(id);
    if dir.exists() {
        fs::remove_dir_all(dir)?;
    }
    invalidate_skills_cache(state);
    Ok(())
}
