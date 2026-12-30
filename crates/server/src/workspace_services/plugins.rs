//! Plugin catalog, installation (built-in catalog or local directory), enable/disable, and removal.

use std::{
    collections::HashMap,
    fs,
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use rushdino_common::plugins::{default_enabled, find_plugin, PluginManifest, PLUGINS};
use rushdino_common::{AppError, Result};
use sqlx::SqlitePool;
use tempfile::TempDir;

use crate::state::AppState;

// Serialize filesystem swaps, SQLite writes and publication of each new runtime snapshot.
static MUTATION: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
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
    pub built_in: bool,
    pub default_enabled: bool,
    pub tools: Vec<String>,
    pub views: Vec<String>,
    pub installed: bool,
    pub enabled: bool,
    pub skills: Vec<String>,
    pub connector_count: usize,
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
    /// Built-in catalog plugin ID (e.g. `software-factory`, `design-studio`).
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

#[derive(sqlx::FromRow)]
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

fn active(id: &str, row: Option<(&str, bool)>) -> bool {
    match row {
        None => default_enabled(id),
        Some((source, enabled)) => {
            enabled
                && (source == "catalog") == find_plugin(id).is_some()
                && validate_plugin_id(id).is_ok()
        }
    }
}

async fn records(pool: &SqlitePool) -> Result<Vec<PluginRecord>> {
    let rows = sqlx::query_as::<_, InstalledRow>(
        "SELECT id, name, version, description, source, enabled, manifest_json, installed_at FROM installed_plugins",
    )
    .fetch_all(pool)
    .await?;
    let mut installed: HashMap<_, _> = rows.into_iter().map(|row| (row.id.clone(), row)).collect();
    let mut items = Vec::new();

    for catalog in PLUGINS {
        // An older local install may share an ID introduced in a newer release.
        // Never grant it the corresponding built-in capabilities.
        if installed
            .get(catalog.id)
            .is_some_and(|row| row.source != "catalog")
        {
            continue;
        }
        let row = installed.remove(catalog.id);
        let manifest: PluginManifest = serde_json::from_str(catalog.manifest_json)
            .map_err(|e| AppError::Agent(format!("invalid catalog plugin manifest: {e}")))?;
        let default_enabled = default_enabled(catalog.id);
        items.push(PluginRecord {
            id: manifest.id,
            name: manifest.name,
            version: manifest.version,
            description: manifest.description,
            category: manifest.category,
            source: "catalog".into(),
            built_in: true,
            default_enabled,
            installed: default_enabled || row.is_some(),
            enabled: active(
                catalog.id,
                row.as_ref().map(|row| (row.source.as_str(), row.enabled)),
            ),
            skills: manifest.skills,
            tools: manifest.tools,
            views: manifest.views,
            connector_count: manifest.connectors.len(),
            installed_at: row.map(|row| row.installed_at),
        });
    }

    let mut custom: Vec<_> = installed.into_values().collect();
    custom.sort_by(|a, b| a.id.cmp(&b.id));
    for row in custom {
        let manifest: Option<PluginManifest> = serde_json::from_str(&row.manifest_json).ok();
        items.push(PluginRecord {
            built_in: false,
            default_enabled: false,
            tools: Vec::new(),
            views: Vec::new(),
            installed: true,
            enabled: active(&row.id, Some((&row.source, row.enabled))),
            id: row.id,
            name: row.name,
            version: row.version,
            description: row.description,
            source: row.source,
            category: manifest
                .as_ref()
                .map(|m| m.category.clone())
                .unwrap_or_default(),
            connector_count: manifest.as_ref().map_or(0, |m| m.connectors.len()),
            skills: manifest.map(|m| m.skills).unwrap_or_default(),
            installed_at: Some(row.installed_at),
        });
    }
    Ok(items)
}

pub(crate) async fn list_plugins(state: &AppState) -> Result<PluginsListResponse> {
    Ok(PluginsListResponse {
        items: records(&state.pool()).await?,
    })
}

pub(crate) async fn enabled_plugin_ids(pool: &SqlitePool) -> Result<Vec<String>> {
    // Job authorization needs only the persisted selection, never package contents.
    let rows = sqlx::query_as::<_, (String, String, bool)>(
        "SELECT id, source, enabled FROM installed_plugins",
    )
    .fetch_all(pool)
    .await?;
    let mut ids: HashMap<_, _> = rows
        .into_iter()
        .map(|(id, source, enabled)| (id, (source, enabled)))
        .collect();
    let mut enabled = Vec::new();
    for plugin in PLUGINS {
        let row = ids.remove(plugin.id);
        if active(
            plugin.id,
            row.as_ref()
                .map(|(source, enabled)| (source.as_str(), *enabled)),
        ) {
            enabled.push(plugin.id.to_owned());
        }
    }
    for (id, (source, selected)) in ids {
        if active(&id, Some((&source, selected))) {
            enabled.push(id);
        }
    }
    enabled.sort();
    Ok(enabled)
}

async fn publish(state: &AppState) -> Result<()> {
    // Runtime refresh also publishes a selection after loading settings.
    let refresh = state.runtime.refresh_lock.lock().await;
    let ids = enabled_plugin_ids(&state.pool()).await?;
    let telegram_enabled = ids.iter().any(|id| id == "telegram");
    state.runtime.skills.set_enabled_plugins(ids);
    drop(refresh);
    state
        .telegram
        .set_plugin_enabled(state, telegram_enabled)
        .await?;
    Ok(())
}

async fn lookup(state: &AppState, id: &str) -> Result<PluginRecord> {
    records(&state.pool())
        .await?
        .into_iter()
        .find(|p| p.id == id && p.installed)
        .ok_or_else(|| AppError::NotFound(format!("plugin is not installed: {id}")))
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
    fs::create_dir_all(dest_dir)?;
    for rel in files {
        if rel == Path::new(".disabled") {
            continue;
        }
        if let Ok(skill_file) = rel.strip_prefix("skills") {
            let declared = skill_file
                .iter()
                .next()
                .and_then(|name| name.to_str())
                .is_some_and(|name| manifest.skills.iter().any(|skill| skill == name));
            if !declared {
                return Err(AppError::Validation(format!(
                    "undeclared plugin skill: {}",
                    rel.display()
                )));
            }
        }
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

fn staging_dir(root: &Path) -> Result<TempDir> {
    fs::create_dir_all(root)?;
    if !fs::symlink_metadata(root)?.is_dir() {
        return Err(AppError::Validation("invalid plugins directory".into()));
    }
    Ok(tempfile::tempdir_in(root)?)
}

struct Package {
    manifest: PluginManifest,
    json: String,
    source: String,
    staged: Option<TempDir>,
}

fn local_package(root: &Path, path: &str) -> Result<Package> {
    let src = Path::new(path)
        .canonicalize()
        .map_err(|e| AppError::Validation(format!("cannot read plugin path: {e}")))?;
    let manifest_path = src.join("plugin.json");
    let meta = fs::symlink_metadata(&manifest_path)
        .map_err(|e| AppError::Validation(format!("missing or unreadable plugin.json: {e}")))?;
    if !meta.is_file() || meta.len() > MAX_PLUGIN_FILE_BYTES {
        return Err(AppError::Validation(
            "plugin.json must be a regular file up to 512 KiB".into(),
        ));
    }
    let json = fs::read_to_string(&manifest_path)?;
    let manifest: PluginManifest = serde_json::from_str(&json)
        .map_err(|e| AppError::Validation(format!("invalid plugin.json: {e}")))?;
    validate_plugin_id(&manifest.id)?;
    if find_plugin(&manifest.id).is_some() {
        return Err(AppError::Conflict(format!(
            "reserved catalog plugin id: {}",
            manifest.id
        )));
    }
    if !manifest.tools.is_empty() || !manifest.views.is_empty() {
        return Err(AppError::Validation(
            "only built-in plugins can provide tools and views".into(),
        ));
    }
    let staged = staging_dir(root)?;
    let dest = root.canonicalize()?.join(&manifest.id);
    if src.starts_with(&dest) || staged.path().canonicalize()?.starts_with(&src) {
        return Err(AppError::Validation(
            "plugin source overlaps install location".into(),
        ));
    }
    let incoming = staged.path().join("incoming");
    copy_local_plugin_files(&src, &incoming, &manifest)?;
    if fs::read_to_string(incoming.join("plugin.json"))? != json {
        return Err(AppError::Validation(
            "plugin.json changed during installation".into(),
        ));
    }
    Ok(Package {
        manifest,
        json,
        source: format!("local:{}", src.display()),
        staged: Some(staged),
    })
}

fn catalog_package(id: &str) -> Result<Package> {
    validate_plugin_id(id)?;
    let catalog = find_plugin(id)
        .ok_or_else(|| AppError::NotFound(format!("unknown catalog plugin: {id}")))?;
    let manifest = serde_json::from_str(catalog.manifest_json)
        .map_err(|e| AppError::Agent(format!("invalid catalog plugin manifest: {e}")))?;
    Ok(Package {
        manifest,
        json: catalog.manifest_json.into(),
        source: "catalog".into(),
        staged: None,
    })
}

// Hold the previous package until SQLite confirms the change. Dropping the
// guard on any error restores it, including failures to move the incoming tree.
struct Swap<'a> {
    state: &'a AppState,
    staged: Option<TempDir>,
    dest: PathBuf,
    replaced: bool,
    incoming: bool,
}

impl<'a> Swap<'a> {
    fn apply(state: &'a AppState, staged: TempDir, dest: PathBuf, installed: bool) -> Result<Self> {
        let previous = staged.path().join("previous");
        let incoming = staged.path().join("incoming");
        let mut swap = Self {
            state,
            staged: Some(staged),
            dest,
            replaced: false,
            incoming: false,
        };
        if swap.dest.try_exists()? || swap.dest.is_symlink() {
            if !installed || !fs::symlink_metadata(&swap.dest)?.is_dir() {
                return Err(AppError::Conflict(
                    "plugin destination is already occupied".into(),
                ));
            }
            fs::rename(&swap.dest, previous)?;
            swap.replaced = true;
        }
        if incoming.try_exists()? {
            fs::rename(incoming, &swap.dest)?;
            swap.incoming = true;
        }
        Ok(swap)
    }

    fn commit(mut self) {
        self.staged.take();
    }
}

impl Drop for Swap<'_> {
    fn drop(&mut self) {
        let Some(staged) = self.staged.take() else {
            return;
        };
        if self.incoming && fs::rename(&self.dest, staged.path().join("incoming")).is_err()
            || self.replaced && fs::rename(staged.path().join("previous"), &self.dest).is_err()
        {
            tracing::error!(backup = ?staged.keep(), "could not roll back plugin files");
        }
        // A reader could have observed a transient directory between renames.
        self.state.runtime.skills.invalidate_cache();
    }
}

async fn save(state: &AppState, package: Package, toggle: Option<bool>) -> Result<PluginRecord> {
    let Package {
        manifest,
        json,
        source,
        staged,
    } = package;
    let pool = state.pool();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let previous: Option<String> =
        sqlx::query_scalar("SELECT source FROM installed_plugins WHERE id = ?")
            .bind(&manifest.id)
            .fetch_optional(&mut *tx)
            .await?;
    if previous
        .as_ref()
        .is_some_and(|old| (old == "catalog") != (source == "catalog"))
    {
        return Err(AppError::Conflict(format!(
            "plugin id already in use: {}",
            manifest.id
        )));
    }
    sqlx::query(
        "INSERT INTO installed_plugins (id, name, version, description, source, enabled, manifest_json) \
         VALUES (?1, ?2, ?3, ?4, ?5, COALESCE(?6, 1), ?7) \
         ON CONFLICT(id) DO UPDATE SET \
            name = excluded.name, version = excluded.version, description = excluded.description, \
            source = excluded.source, enabled = COALESCE(?6, installed_plugins.enabled), \
            manifest_json = excluded.manifest_json, updated_at = excluded.updated_at",
    )
    .bind(&manifest.id).bind(&manifest.name).bind(&manifest.version).bind(&manifest.description)
    .bind(source).bind(toggle).bind(json).execute(&mut *tx).await?;
    let swap = staged
        .map(|dir| {
            Swap::apply(
                state,
                dir,
                plugins_root(state).join(&manifest.id),
                previous.is_some(),
            )
        })
        .transpose()?;
    tx.commit().await?;
    if let Some(swap) = swap {
        swap.commit();
    }
    publish(state).await?;
    lookup(state, &manifest.id).await
}

pub(crate) async fn install_plugin(
    state: &AppState,
    payload: InstallPluginRequest,
) -> Result<PluginRecord> {
    let package = match (
        payload
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        payload
            .path
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty()),
    ) {
        (Some(id), None) => catalog_package(id)?,
        (None, Some(path)) => {
            let root = plugins_root(state);
            tokio::task::spawn_blocking(move || local_package(&root, &path))
                .await
                .map_err(|e| AppError::Agent(e.to_string()))??
        }
        _ => {
            return Err(AppError::Validation(
                "supply either a catalog plugin id or a local directory path".into(),
            ))
        }
    };
    let _guard = MUTATION.lock().await;
    save(state, package, None).await
}

pub(crate) async fn update_plugin(
    state: &AppState,
    id: &str,
    payload: UpdatePluginRequest,
) -> Result<PluginRecord> {
    validate_plugin_id(id)?;
    let _guard = MUTATION.lock().await;
    let plugin = lookup(state, id).await?;
    if plugin.built_in {
        return save(state, catalog_package(id)?, Some(payload.enabled)).await;
    }
    if find_plugin(id).is_some() || plugin.source == "catalog" {
        return Err(AppError::Conflict(format!(
            "remove obsolete plugin before reinstalling: {id}"
        )));
    }
    sqlx::query("UPDATE installed_plugins SET enabled = ?, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id = ?")
        .bind(payload.enabled).bind(id).execute(state.pool().as_ref()).await?;
    publish(state).await?;
    Ok(PluginRecord {
        enabled: payload.enabled,
        ..plugin
    })
}

pub(crate) async fn uninstall_plugin(state: &AppState, id: &str) -> Result<()> {
    validate_plugin_id(id)?;
    let _guard = MUTATION.lock().await;
    let plugin = lookup(state, id).await?;
    if plugin.default_enabled {
        save(state, catalog_package(id)?, Some(false)).await?;
        return Ok(());
    }
    let mut tx = state.pool().begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query("DELETE FROM installed_plugins WHERE id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let swap = if plugin.source != "catalog" {
        let root = plugins_root(state);
        Some(Swap::apply(
            state,
            staging_dir(&root)?,
            root.join(id),
            true,
        )?)
    } else {
        None
    };
    tx.commit().await?;
    if let Some(swap) = swap {
        swap.commit();
    }
    publish(state).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conflicting_local_rows_never_activate_compiled_tools() {
        assert!(active("video", None));
        assert!(!active("video", Some(("local:/legacy", true))));
        assert!(!active("video", Some(("catalog", false))));
        assert!(!active("retired", Some(("catalog", true))));
        assert!(active("custom", Some(("local:/custom", true))));
        assert!(!active("../escape", Some(("local:/custom", true))));
    }
}
