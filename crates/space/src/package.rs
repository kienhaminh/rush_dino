//! Declarative folder-based Space packages (`space.toml`, `migrations/*.sql`, `skills/<name>/SKILL.md`).

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use async_trait::async_trait;
use rushdino_agent::tool_registry::Tool;
use rushdino_common::{skill_format, AppError, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sqlx::{Column, Row, TypeInfo, ValueRef};
use tokio::process::Command;

use crate::{
    checked_main_tools, checked_screens, checked_skills, validate_id, Space, SpaceMigration,
    SpaceReader, SpaceScreenSpec, SpaceSkillSpec, MAX_MAIN_TOOLS,
};

const MANIFEST_FILE: &str = "space.toml";

const BUILD_SPACE_TOML: &str = include_str!("../../../spaces/build/space.toml");
const BUILD_MIGRATION_001: &str =
    include_str!("../../../spaces/build/migrations/001_build_tables.sql");
const BUILD_MIGRATION_002: &str =
    include_str!("../../../spaces/build/migrations/002_build_projects.sql");
const BUILD_MIGRATION_003: &str =
    include_str!("../../../spaces/build/migrations/003_simplify_projects.sql");
const BUILD_MIGRATION_004: &str =
    include_str!("../../../spaces/build/migrations/004_session_worktrees.sql");
const BUILD_MIGRATION_005: &str = include_str!("../../../spaces/build/migrations/005_pins.sql");
const BUILD_WORKFLOW_SKILL: &str =
    include_str!("../../../spaces/build/skills/build-workflow/SKILL.md");

const RESEARCH_SPACE_TOML: &str = include_str!("../../../spaces/research/space.toml");
const RESEARCH_MIGRATIONS: &[(&str, &str)] = &[(
    "001_research_tables.sql",
    include_str!("../../../spaces/research/migrations/001_research_tables.sql"),
)];
const RESEARCH_SKILLS: &[(&str, &str)] = &[(
    "research-workflow",
    include_str!("../../../spaces/research/skills/research-workflow/SKILL.md"),
)];
const OFFICE_SPACE_TOML: &str = include_str!("../../../spaces/office/space.toml");
const OFFICE_MIGRATION_001: &str =
    include_str!("../../../spaces/office/migrations/001_office_pages.sql");
const OFFICE_MIGRATION_002: &str =
    include_str!("../../../spaces/office/migrations/002_office_page_authors.sql");
const OFFICE_WRITER_SKILL: &str =
    include_str!("../../../spaces/office/skills/office-writer/SKILL.md");
const DESIGN_SPACE_TOML: &str = include_str!("../../../spaces/design/space.toml");
const DESIGN_MIGRATION_001: &str =
    include_str!("../../../spaces/design/migrations/001_design_files.sql");
const DESIGN_WORKFLOW_SKILL: &str =
    include_str!("../../../spaces/design/skills/design-workflow/SKILL.md");

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BundledSpaceSpec {
    pub id: &'static str,
    pub version: &'static str,
    pub description: &'static str,
    pub source: &'static str,
}

const BUNDLED_SPACE_CATALOG: &[BundledSpaceSpec] = &[
    BundledSpaceSpec {
        id: "build",
        version: "0.4.0",
        description: "Project folders, per-session branches and a Main-led build team.",
        source: "builtin:build",
    },
    BundledSpaceSpec {
        id: "research",
        version: "0.1.0",
        description: "Experiment projects, one branch per experiment, and the runs, metrics and papers the team records.",
        source: "builtin:research",
    },
    BundledSpaceSpec {
        id: "office",
        version: "0.2.0",
        description:
            "Pages in a tree, a block editor with to-dos and inline tables, and Dino beside every page.",
        source: "builtin:office",
    },
    BundledSpaceSpec {
        id: "design",
        version: "0.1.0",
        description: "Design files as folders of SVG and HTML frames, drawn by bots.",
        source: "builtin:design",
    },
];

/// Writes the bundled `research` package files into `dir`. Existing migration files are left as
/// they are so recorded checksums stay intact; the manifest and skills are refreshed.
fn write_research_package(dir: &Path) -> Result<()> {
    let migrations_dir = dir.join("migrations");
    fs::create_dir_all(&migrations_dir)?;
    for (name, sql) in RESEARCH_MIGRATIONS {
        let path = migrations_dir.join(name);
        if !path.exists() {
            fs::write(&path, sql)?;
        }
    }
    for (name, body) in RESEARCH_SKILLS {
        let skill_dir = dir.join("skills").join(name);
        fs::create_dir_all(&skill_dir)?;
        let path = skill_dir.join("SKILL.md");
        if fs::read_to_string(&path).ok().as_deref() != Some(*body) {
            fs::write(&path, body)?;
        }
    }
    let manifest_path = dir.join(MANIFEST_FILE);
    if fs::read_to_string(&manifest_path).ok().as_deref() != Some(RESEARCH_SPACE_TOML) {
        fs::write(&manifest_path, RESEARCH_SPACE_TOML)?;
    }
    Ok(())
}

/// The files of the bundled `office` package, as (path inside the package, contents).
const OFFICE_PACKAGE_FILES: &[(&str, &str)] = &[
    (MANIFEST_FILE, OFFICE_SPACE_TOML),
    ("migrations/001_office_pages.sql", OFFICE_MIGRATION_001),
    (
        "migrations/002_office_page_authors.sql",
        OFFICE_MIGRATION_002,
    ),
    ("skills/office-writer/SKILL.md", OFFICE_WRITER_SKILL),
];

/// Writes the bundled `office` files into `dir`. Existing migrations are never rewritten, so
/// their recorded checksums stay intact; the manifest and skill are refreshed.
fn write_office_package(dir: &Path) -> Result<()> {
    for (rel, contents) in OFFICE_PACKAGE_FILES {
        let path = dir.join(rel);
        if rel.starts_with("migrations/") && path.exists() {
            continue;
        }
        if fs::read_to_string(&path).ok().as_deref() == Some(*contents) {
            continue;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, contents)?;
    }
    Ok(())
}

/// Built-in Space packages bundled in the binary for optional one-click installation.
pub fn bundled_space_catalog() -> &'static [BundledSpaceSpec] {
    BUNDLED_SPACE_CATALOG
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpaceManifest {
    pub id: String,
    #[serde(default)]
    pub version: Option<String>,
    pub description: String,
    #[serde(default)]
    pub queries: Vec<SpaceQuerySpec>,
    #[serde(default)]
    pub screens: Vec<SpaceScreenSpec>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpaceQuerySpec {
    pub name: String,
    pub description: String,
    pub sql: String,
    #[serde(default)]
    pub params: Vec<SpaceQueryParamSpec>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpaceQueryParamSpec {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_param_kind")]
    pub kind: String,
    #[serde(default)]
    pub required: bool,
}

fn default_param_kind() -> String {
    "string".to_owned()
}

pub struct FolderSpace {
    id: String,
    version: Option<String>,
    description: String,
    migrations: Vec<SpaceMigration>,
    queries: Vec<SpaceQuerySpec>,
    skills: Vec<SpaceSkillSpec>,
    screens: Vec<SpaceScreenSpec>,
    root: PathBuf,
}

impl FolderSpace {
    pub fn root(&self) -> &Path {
        &self.root
    }
}

impl Space for FolderSpace {
    fn id(&self) -> &str {
        &self.id
    }

    fn version(&self) -> Option<&str> {
        self.version.as_deref()
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn migrations(&self) -> &[SpaceMigration] {
        &self.migrations
    }

    fn main_tools(&self, reader: SpaceReader) -> Vec<Arc<dyn Tool>> {
        self.queries
            .iter()
            .cloned()
            .map(|spec| {
                Arc::new(FolderQueryTool {
                    spec,
                    reader: reader.clone(),
                }) as Arc<dyn Tool>
            })
            .collect()
    }

    fn skills(&self) -> Vec<SpaceSkillSpec> {
        self.skills.clone()
    }

    fn screens(&self) -> Vec<SpaceScreenSpec> {
        self.screens.clone()
    }
}

struct FolderQueryTool {
    spec: SpaceQuerySpec,
    reader: SpaceReader,
}

#[async_trait]
impl Tool for FolderQueryTool {
    fn name(&self) -> &str {
        &self.spec.name
    }

    fn description(&self) -> &str {
        &self.spec.description
    }

    fn parameters(&self) -> Value {
        let mut properties = Map::new();
        let mut required = Vec::new();
        for param in &self.spec.params {
            properties.insert(
                param.name.clone(),
                json!({
                    "type": json_schema_type(&param.kind),
                    "description": param.description,
                }),
            );
            if param.required {
                required.push(Value::String(param.name.clone()));
            }
        }
        let mut schema = Map::new();
        schema.insert("type".to_owned(), json!("object"));
        schema.insert("properties".to_owned(), Value::Object(properties));
        if !required.is_empty() {
            schema.insert("required".to_owned(), Value::Array(required));
        }
        Value::Object(schema)
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let obj = match &args {
            Value::Null => None,
            Value::Object(map) => Some(map),
            _ => {
                return Err(AppError::Validation(format!(
                    "tool {} expects an object of arguments",
                    self.spec.name
                )))
            }
        };

        let mut query = sqlx::query(&self.spec.sql);
        for param in &self.spec.params {
            let value = obj.and_then(|map| map.get(&param.name));
            if param.required && matches!(value, None | Some(Value::Null)) {
                return Err(AppError::Validation(format!(
                    "tool {} requires parameter `{}`",
                    self.spec.name, param.name
                )));
            }
            query = bind_json_param(query, &param.kind, value, &param.name)?;
        }

        let rows = query.fetch_all(self.reader.pool()).await?;
        let json_rows: Vec<Value> = rows.iter().map(sqlite_row_to_json).collect();
        Ok(serde_json::to_string(&json!({ "rows": json_rows }))
            .map_err(|err| AppError::Validation(format!("failed to encode query rows: {err}")))?)
    }
}

fn json_schema_type(kind: &str) -> &'static str {
    match kind {
        "integer" => "integer",
        "number" => "number",
        "boolean" => "boolean",
        _ => "string",
    }
}

fn bind_json_param<'q>(
    query: sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments<'q>>,
    kind: &str,
    value: Option<&Value>,
    param_name: &str,
) -> Result<sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments<'q>>> {
    let Some(value) = value else {
        return Ok(query.bind(Option::<String>::None));
    };
    if value.is_null() {
        return Ok(query.bind(Option::<String>::None));
    }
    match kind {
        "string" => match value.as_str() {
            Some(s) => Ok(query.bind(s.to_owned())),
            None => Err(AppError::Validation(format!(
                "parameter `{param_name}` must be a string"
            ))),
        },
        "integer" => match value.as_i64() {
            Some(i) => Ok(query.bind(i)),
            None => Err(AppError::Validation(format!(
                "parameter `{param_name}` must be an integer"
            ))),
        },
        "number" => match value.as_f64() {
            Some(n) => Ok(query.bind(n)),
            None => Err(AppError::Validation(format!(
                "parameter `{param_name}` must be a number"
            ))),
        },
        "boolean" => match value.as_bool() {
            Some(b) => Ok(query.bind(b)),
            None => Err(AppError::Validation(format!(
                "parameter `{param_name}` must be a boolean"
            ))),
        },
        other => Err(AppError::Validation(format!(
            "unsupported parameter kind {other:?}"
        ))),
    }
}

fn sqlite_row_to_json(row: &sqlx::sqlite::SqliteRow) -> Value {
    let mut obj = Map::new();
    for (idx, col) in row.columns().iter().enumerate() {
        let name = col.name().to_owned();
        let value = match row.try_get_raw(idx) {
            Ok(raw) if raw.is_null() => Value::Null,
            Ok(raw) => match raw.type_info().name() {
                "INTEGER" | "INT" | "BIGINT" | "SMALLINT" | "TINYINT" => row
                    .try_get::<i64, _>(idx)
                    .map(|v| json!(v))
                    .unwrap_or(Value::Null),
                "REAL" | "FLOAT" | "DOUBLE" => row
                    .try_get::<f64, _>(idx)
                    .map(|v| json!(v))
                    .unwrap_or(Value::Null),
                "BOOLEAN" => row
                    .try_get::<bool, _>(idx)
                    .map(|v| json!(v))
                    .unwrap_or(Value::Null),
                "BLOB" => row
                    .try_get::<Vec<u8>, _>(idx)
                    .map(|bytes| {
                        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
                        Value::String(hex)
                    })
                    .unwrap_or(Value::Null),
                _ => row
                    .try_get::<String, _>(idx)
                    .map(Value::String)
                    .unwrap_or(Value::Null),
            },
            Err(_) => Value::Null,
        };
        obj.insert(name, value);
    }
    Value::Object(obj)
}

pub fn load_package(dir: &Path) -> Result<FolderSpace> {
    if !dir.is_dir() {
        return Err(AppError::Validation(format!(
            "space package `{}` is not a directory",
            dir.display()
        )));
    }
    reject_symlinks(dir)?;

    let manifest_path = dir.join(MANIFEST_FILE);
    let manifest_raw = fs::read_to_string(&manifest_path).map_err(|err| {
        AppError::Validation(format!(
            "failed to read `{}`: {err}",
            manifest_path.display()
        ))
    })?;
    let manifest: SpaceManifest = toml::from_str(&manifest_raw).map_err(|err| {
        AppError::Validation(format!("invalid `{}`: {err}", manifest_path.display()))
    })?;

    validate_id(&manifest.id)?;
    if manifest.description.trim().is_empty() {
        return Err(AppError::Validation(format!(
            "space `{}` description cannot be empty",
            manifest.id
        )));
    }
    if manifest.queries.len() > MAX_MAIN_TOOLS {
        return Err(AppError::Validation(format!(
            "space `{}` declares {} queries; max is {MAX_MAIN_TOOLS}",
            manifest.id,
            manifest.queries.len()
        )));
    }

    let mut seen_queries = BTreeSet::new();
    let prefix = format!("{}_", manifest.id);
    for query in &manifest.queries {
        if !query.name.starts_with(&prefix) {
            return Err(AppError::Validation(format!(
                "space `{}` query `{}` must start with `{prefix}`",
                manifest.id, query.name
            )));
        }
        if !seen_queries.insert(query.name.clone()) {
            return Err(AppError::Validation(format!(
                "space `{}` declares duplicate query `{}`",
                manifest.id, query.name
            )));
        }
        validate_read_only_sql(&query.sql, &query.name)?;
        for param in &query.params {
            if !matches!(
                param.kind.as_str(),
                "string" | "integer" | "number" | "boolean"
            ) {
                return Err(AppError::Validation(format!(
                    "space `{}` query `{}` parameter `{}` has invalid kind `{}`",
                    manifest.id, query.name, param.name, param.kind
                )));
            }
        }
    }

    let migrations = load_migrations(&dir.join("migrations"), &manifest.id)?;
    let skills = load_skills(&dir.join("skills"))?;

    let space = FolderSpace {
        id: manifest.id,
        version: manifest
            .version
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty()),
        description: manifest.description.trim().to_owned(),
        migrations,
        queries: manifest.queries,
        skills,
        screens: manifest.screens,
        root: dir.to_path_buf(),
    };

    // Validate full Space contract invariants up front (skills, screens, tool prefix/limits)
    // using a dummy lazy SqlitePool that never touches disk.
    let lazy_pool = sqlx::sqlite::SqlitePoolOptions::new()
        .connect_lazy("sqlite::memory:")
        .map_err(|err| AppError::Validation(err.to_string()))?;
    let reader = SpaceReader::new(lazy_pool);
    checked_main_tools(&space, reader)?;
    checked_skills(&space)?;
    checked_screens(&space)?;

    Ok(space)
}

/// Writes the bundled `design` package files into `dir`.
fn write_design_package(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir.join("migrations"))?;
    fs::create_dir_all(dir.join("skills").join("design-workflow"))?;
    fs::write(dir.join(MANIFEST_FILE), DESIGN_SPACE_TOML)?;
    fs::write(
        dir.join("migrations").join("001_design_files.sql"),
        DESIGN_MIGRATION_001,
    )?;
    fs::write(
        dir.join("skills").join("design-workflow").join("SKILL.md"),
        DESIGN_WORKFLOW_SKILL,
    )?;
    Ok(())
}

/// Brings an installed bundled `design` package up to the bundled manifest and skill; migrations
/// already on disk are never rewritten, so their ledger checksums stay valid.
fn sync_design_package(spaces_dir: &Path) -> Result<()> {
    let dir = spaces_dir.join("design");
    let Ok(meta) = fs::symlink_metadata(&dir) else {
        return Ok(());
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Ok(());
    }
    let skill_dir = dir.join("skills").join("design-workflow");
    fs::create_dir_all(&skill_dir)?;
    let skill_path = skill_dir.join("SKILL.md");
    if fs::read_to_string(&skill_path).ok().as_deref() != Some(DESIGN_WORKFLOW_SKILL) {
        fs::write(&skill_path, DESIGN_WORKFLOW_SKILL)?;
    }
    let manifest_path = dir.join(MANIFEST_FILE);
    if fs::read_to_string(&manifest_path).ok().as_deref() != Some(DESIGN_SPACE_TOML) {
        fs::write(&manifest_path, DESIGN_SPACE_TOML)?;
    }
    Ok(())
}

/// Syncs newly bundled Space assets (`space.toml`, skills, and new migrations) into any
/// already-installed bundled Space package directory without touching existing migration files so
/// `space_migrations` SHA-256 checksums stay intact.
pub fn sync_bundled_space_packages(spaces_dir: &Path) -> Result<()> {
    let research_dir = spaces_dir.join("research");
    if research_dir.exists() {
        let meta = fs::symlink_metadata(&research_dir)?;
        if !meta.file_type().is_symlink() && meta.is_dir() {
            write_research_package(&research_dir)?;
        }
    }

    let office_dir = spaces_dir.join("office");
    if fs::symlink_metadata(&office_dir)
        .is_ok_and(|meta| meta.is_dir() && !meta.file_type().is_symlink())
    {
        write_office_package(&office_dir)?;
    }
    sync_build_package(spaces_dir)?;
    sync_design_package(spaces_dir)
}

fn sync_build_package(spaces_dir: &Path) -> Result<()> {
    let build_dir = spaces_dir.join("build");
    if !build_dir.exists() {
        return Ok(());
    }
    let meta = fs::symlink_metadata(&build_dir)?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Ok(());
    }

    let migrations_dir = build_dir.join("migrations");
    fs::create_dir_all(&migrations_dir)?;
    let mig_002 = migrations_dir.join("002_build_projects.sql");
    if !mig_002.exists() {
        fs::write(&mig_002, BUILD_MIGRATION_002)?;
    }

    let mig_003 = migrations_dir.join("003_simplify_projects.sql");
    if !mig_003.exists() {
        fs::write(&mig_003, BUILD_MIGRATION_003)?;
    }

    let mig_004 = migrations_dir.join("004_session_worktrees.sql");
    if !mig_004.exists() {
        fs::write(&mig_004, BUILD_MIGRATION_004)?;
    }

    let mig_005 = migrations_dir.join("005_pins.sql");
    if !mig_005.exists() {
        fs::write(&mig_005, BUILD_MIGRATION_005)?;
    }

    let skill_dir = build_dir.join("skills").join("build-workflow");
    fs::create_dir_all(&skill_dir)?;
    let skill_path = skill_dir.join("SKILL.md");
    if fs::read_to_string(&skill_path).ok().as_deref() != Some(BUILD_WORKFLOW_SKILL) {
        fs::write(&skill_path, BUILD_WORKFLOW_SKILL)?;
    }

    let manifest_path = build_dir.join(MANIFEST_FILE);
    if fs::read_to_string(&manifest_path).ok().as_deref() != Some(BUILD_SPACE_TOML) {
        fs::write(&manifest_path, BUILD_SPACE_TOML)?;
    }

    Ok(())
}

pub fn load_packages_from_dir(spaces_dir: &Path) -> Result<Vec<Arc<dyn Space>>> {
    if !spaces_dir.exists() {
        return Ok(Vec::new());
    }
    let mut entries: Vec<PathBuf> = fs::read_dir(spaces_dir)?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|name| !name.starts_with('.'))
                && path.is_dir()
        })
        .collect();
    entries.sort();

    let mut out: Vec<Arc<dyn Space>> = Vec::with_capacity(entries.len());
    for dir in entries {
        match load_package(&dir) {
            Ok(space) => out.push(Arc::new(space)),
            Err(err) => {
                tracing::warn!(path = %dir.display(), error = %err, "skipping invalid space package");
            }
        }
    }
    Ok(out)
}

pub async fn install_package_from_source(
    source: &str,
    spaces_dir: &Path,
) -> Result<(FolderSpace, PathBuf)> {
    let source = source.trim();
    if source.is_empty() || source.starts_with('-') || source.chars().any(char::is_control) {
        return Err(AppError::Validation(
            "space install source must be a non-empty local path or git URL".into(),
        ));
    }

    fs::create_dir_all(spaces_dir)?;
    let staging = tempfile::Builder::new()
        .prefix(".install-")
        .tempdir_in(spaces_dir)?;
    let staged_pkg = staging.path().join("pkg");

    if source == "builtin:build" {
        fs::create_dir_all(staged_pkg.join("migrations"))?;
        fs::create_dir_all(staged_pkg.join("skills").join("build-workflow"))?;
        fs::write(staged_pkg.join(MANIFEST_FILE), BUILD_SPACE_TOML)?;
        fs::write(
            staged_pkg.join("migrations").join("001_build_tables.sql"),
            BUILD_MIGRATION_001,
        )?;
        fs::write(
            staged_pkg.join("migrations").join("002_build_projects.sql"),
            BUILD_MIGRATION_002,
        )?;
        fs::write(
            staged_pkg
                .join("migrations")
                .join("003_simplify_projects.sql"),
            BUILD_MIGRATION_003,
        )?;
        fs::write(
            staged_pkg
                .join("migrations")
                .join("004_session_worktrees.sql"),
            BUILD_MIGRATION_004,
        )?;
        fs::write(
            staged_pkg.join("migrations").join("005_pins.sql"),
            BUILD_MIGRATION_005,
        )?;
        fs::write(
            staged_pkg
                .join("skills")
                .join("build-workflow")
                .join("SKILL.md"),
            BUILD_WORKFLOW_SKILL,
        )?;
    } else if source == "builtin:research" {
        write_research_package(&staged_pkg)?;
    } else if source == "builtin:office" {
        fs::create_dir_all(&staged_pkg)?;
        write_office_package(&staged_pkg)?;
    } else if source == "builtin:design" {
        write_design_package(&staged_pkg)?;
    } else if is_remote_git_url(source) {
        let output = Command::new("git")
            .env("GIT_TERMINAL_PROMPT", "0")
            .args(["clone", "--depth", "1", "--", source])
            .arg(&staged_pkg)
            .output()
            .await
            .map_err(AppError::Io)?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            return Err(AppError::Validation(format!(
                "git clone failed for `{source}`: {stderr}"
            )));
        }
        let git_dir = staged_pkg.join(".git");
        if git_dir.exists() {
            fs::remove_dir_all(&git_dir)?;
        }
    } else {
        let src_path = Path::new(source);
        if !src_path.is_dir() {
            return Err(AppError::Validation(format!(
                "space source `{source}` is neither an existing directory nor an allowed git URL (https://, ssh://, git@)"
            )));
        }
        copy_dir_no_symlinks(src_path, &staged_pkg)?;
    }

    let loaded = load_package(&staged_pkg)?;
    let target_dir = spaces_dir.join(&loaded.id);
    if target_dir.exists() {
        return Err(AppError::Conflict(format!(
            "space package `{}` is already installed at `{}`",
            loaded.id,
            target_dir.display()
        )));
    }

    fs::rename(&staged_pkg, &target_dir)?;
    let final_loaded = load_package(&target_dir)?;
    Ok((final_loaded, target_dir))
}

pub fn remove_package_dir(spaces_dir: &Path, id: &str) -> Result<bool> {
    validate_id(id)?;
    let target = spaces_dir.join(id);
    if !target.exists() {
        return Ok(false);
    }
    let meta = fs::symlink_metadata(&target)?;
    if meta.file_type().is_symlink() {
        return Err(AppError::Refused {
            kind: rushdino_common::error::RefusalKind::Conflict,
            code: "space_symlink_target",
            message: format!(
                "refusing to remove symlinked space directory `{}`",
                target.display()
            ),
        });
    }
    fs::remove_dir_all(&target)?;
    Ok(true)
}

fn is_remote_git_url(source: &str) -> bool {
    source.starts_with("https://")
        || source.starts_with("ssh://")
        || (source.starts_with("git@") && source.contains(':'))
}

fn validate_read_only_sql(sql: &str, name: &str) -> Result<()> {
    let trimmed = sql.trim();
    if trimmed.is_empty() {
        return Err(AppError::Validation(format!(
            "query `{name}` SQL cannot be empty"
        )));
    }
    let body = trimmed.strip_suffix(';').unwrap_or(trimmed).trim();
    if body.contains(';') {
        return Err(AppError::Validation(format!(
            "query `{name}` SQL must contain a single read-only statement"
        )));
    }
    let upper = body.to_ascii_uppercase();
    if !(upper.starts_with("SELECT") || upper.starts_with("WITH")) {
        return Err(AppError::Validation(format!(
            "query `{name}` SQL must start with SELECT or WITH"
        )));
    }
    Ok(())
}

fn load_migrations(dir: &Path, space_id: &str) -> Result<Vec<SpaceMigration>> {
    if !dir.is_dir() {
        return Err(AppError::Validation(format!(
            "space `{space_id}` must include a `migrations/` directory"
        )));
    }
    let mut files: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.is_file() && path.extension().is_some_and(|e| e == "sql"))
        .collect();
    files.sort();
    if files.is_empty() {
        return Err(AppError::Validation(format!(
            "space `{space_id}` has no `.sql` files in `migrations/`"
        )));
    }

    let mut migrations = Vec::with_capacity(files.len());
    let mut prev_version = 0_i64;
    for path in files {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or_else(|| AppError::Validation("invalid migration filename".into()))?;
        let (ver_str, desc_raw) = stem.split_once('_').ok_or_else(|| {
            AppError::Validation(format!(
                "migration `{}` must follow `<NNN>_<description>.sql`",
                path.display()
            ))
        })?;
        let version: i64 = ver_str.parse().map_err(|_| {
            AppError::Validation(format!(
                "migration `{}` must start with an integer version",
                path.display()
            ))
        })?;
        if version <= 0 || version <= prev_version {
            return Err(AppError::Validation(format!(
                "migration `{}` version {version} must be strictly increasing positive integers",
                path.display()
            )));
        }
        prev_version = version;
        let description = desc_raw.replace('_', " ");
        let sql = fs::read_to_string(&path)?;
        migrations.push(SpaceMigration::owned(version, description, sql));
    }
    Ok(migrations)
}

fn load_skills(dir: &Path) -> Result<Vec<SpaceSkillSpec>> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    if !dir.is_dir() {
        return Err(AppError::Validation(
            "space `skills` entry must be a directory".into(),
        ));
    }
    let mut subdirs: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.is_dir())
        .collect();
    subdirs.sort();

    let mut skills = Vec::new();
    for subdir in subdirs {
        let dir_name = subdir
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| AppError::Validation("invalid skill directory name".into()))?;
        let skill_path = subdir.join("SKILL.md");
        if !skill_path.is_file() {
            return Err(AppError::Validation(format!(
                "skill directory `{}` is missing SKILL.md",
                subdir.display()
            )));
        }
        let raw = fs::read_to_string(&skill_path)?;
        let doc = skill_format::parse(&raw)?;
        if doc.frontmatter.name != dir_name {
            return Err(AppError::Validation(format!(
                "skill `{}` name {:?} must match folder name {:?}",
                skill_path.display(),
                doc.frontmatter.name,
                dir_name
            )));
        }
        skills.push(SpaceSkillSpec {
            name: doc.frontmatter.name.clone(),
            description: doc.frontmatter.description.clone(),
            instructions: doc.body.clone(),
            tools: doc.frontmatter.tools(),
        });
    }
    Ok(skills)
}

fn reject_symlinks(dir: &Path) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            return Err(AppError::Validation(format!(
                "space package cannot contain symlinks (`{}`)",
                path.display()
            )));
        }
        if meta.is_dir() {
            reject_symlinks(&path)?;
        }
    }
    Ok(())
}

fn copy_dir_no_symlinks(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let src_path = entry.path();
        let name = entry.file_name();
        if name == ".git" {
            continue;
        }
        let meta = fs::symlink_metadata(&src_path)?;
        if meta.file_type().is_symlink() {
            return Err(AppError::Validation(format!(
                "space package cannot contain symlinks (`{}`)",
                src_path.display()
            )));
        }
        let dst_path = dst.join(name);
        if meta.is_dir() {
            copy_dir_no_symlinks(&src_path, &dst_path)?;
        } else if meta.is_file() {
            fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "package_tests.rs"]
mod tests;
