use std::{fs, path::Path};

use rushdino_common::Result;
use serde::Serialize;

use super::manifest::MANIFEST_FILE;

const BUILD_SPACE_TOML: &str = include_str!("../../../../spaces/build/space.toml");
const BUILD_MIGRATION_001: &str =
    include_str!("../../../../spaces/build/migrations/001_build_tables.sql");
const BUILD_MIGRATION_002: &str =
    include_str!("../../../../spaces/build/migrations/002_build_projects.sql");
const BUILD_MIGRATION_003: &str =
    include_str!("../../../../spaces/build/migrations/003_simplify_projects.sql");
const BUILD_MIGRATION_004: &str =
    include_str!("../../../../spaces/build/migrations/004_session_worktrees.sql");
const BUILD_MIGRATION_005: &str = include_str!("../../../../spaces/build/migrations/005_pins.sql");
const BUILD_MIGRATION_006: &str =
    include_str!("../../../../spaces/build/migrations/006_threads.sql");
const BUILD_WORKFLOW_SKILL: &str =
    include_str!("../../../../spaces/build/skills/build-workflow/SKILL.md");

const RESEARCH_SPACE_TOML: &str = include_str!("../../../../spaces/research/space.toml");
const RESEARCH_MIGRATIONS: &[(&str, &str)] = &[(
    "001_research_tables.sql",
    include_str!("../../../../spaces/research/migrations/001_research_tables.sql"),
)];
const RESEARCH_SKILLS: &[(&str, &str)] = &[(
    "research-workflow",
    include_str!("../../../../spaces/research/skills/research-workflow/SKILL.md"),
)];
const OFFICE_SPACE_TOML: &str = include_str!("../../../../spaces/office/space.toml");
const OFFICE_MIGRATION_001: &str =
    include_str!("../../../../spaces/office/migrations/001_office_pages.sql");
const OFFICE_MIGRATION_002: &str =
    include_str!("../../../../spaces/office/migrations/002_office_page_authors.sql");
const OFFICE_WRITER_SKILL: &str =
    include_str!("../../../../spaces/office/skills/office-writer/SKILL.md");
const DESIGN_SPACE_TOML: &str = include_str!("../../../../spaces/design/space.toml");
const DESIGN_MIGRATION_001: &str =
    include_str!("../../../../spaces/design/migrations/001_design_files.sql");
const DESIGN_WORKFLOW_SKILL: &str =
    include_str!("../../../../spaces/design/skills/design-workflow/SKILL.md");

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
        version: "0.5.0",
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

/// Built-in Space packages bundled in the binary for optional one-click installation.
pub fn bundled_space_catalog() -> &'static [BundledSpaceSpec] {
    BUNDLED_SPACE_CATALOG
}

/// Writes a bundled Space package by its `builtin:<id>` source into `dir`.
/// Returns `Ok(true)` if `source` matched a bundled Space, or `Ok(false)` otherwise.
pub(super) fn write_bundled_package(source: &str, dir: &Path) -> Result<bool> {
    match source {
        "builtin:build" => {
            fs::create_dir_all(dir.join("migrations"))?;
            fs::create_dir_all(dir.join("skills").join("build-workflow"))?;
            fs::write(dir.join(MANIFEST_FILE), BUILD_SPACE_TOML)?;
            fs::write(
                dir.join("migrations").join("001_build_tables.sql"),
                BUILD_MIGRATION_001,
            )?;
            fs::write(
                dir.join("migrations").join("002_build_projects.sql"),
                BUILD_MIGRATION_002,
            )?;
            fs::write(
                dir.join("migrations").join("003_simplify_projects.sql"),
                BUILD_MIGRATION_003,
            )?;
            fs::write(
                dir.join("migrations").join("004_session_worktrees.sql"),
                BUILD_MIGRATION_004,
            )?;
            fs::write(dir.join("migrations").join("005_pins.sql"), BUILD_MIGRATION_005)?;
            fs::write(
                dir.join("migrations").join("006_threads.sql"),
                BUILD_MIGRATION_006,
            )?;
            fs::write(
                dir.join("skills").join("build-workflow").join("SKILL.md"),
                BUILD_WORKFLOW_SKILL,
            )?;
            Ok(true)
        }
        "builtin:research" => {
            write_research_package(dir)?;
            Ok(true)
        }
        "builtin:office" => {
            fs::create_dir_all(dir)?;
            write_office_package(dir)?;
            Ok(true)
        }
        "builtin:design" => {
            write_design_package(dir)?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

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

    let mig_006 = migrations_dir.join("006_threads.sql");
    if !mig_006.exists() {
        fs::write(&mig_006, BUILD_MIGRATION_006)?;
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
