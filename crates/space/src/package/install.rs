use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use rushdino_common::{skill_format, AppError, Result};
use tokio::process::Command;

use crate::{
    checked_main_tools, checked_screens, checked_skills, checked_starter_bots, validate_id, Space,
    SpaceMigration, SpaceReader, SpaceSkillSpec, MAX_MAIN_TOOLS,
};

use super::{
    bundled::write_bundled_package,
    manifest::{validate_read_only_sql, FolderSpace, SpaceManifest, MANIFEST_FILE},
};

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

    let bots = manifest
        .bots
        .into_iter()
        .map(super::manifest::SpaceBotManifest::into_spec)
        .collect();

    let space = FolderSpace {
        id: manifest.id,
        version: manifest
            .version
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty()),
        description: manifest.description.trim().to_owned(),
        migrations,
        queries: manifest.queries,
        bots,
        skills,
        screens: manifest.screens,
        root: dir.to_path_buf(),
    };

    // Validate full Space contract invariants up front (teammates, skills, screens, tool prefix/limits)
    // using a dummy lazy SqlitePool that never touches disk.
    let lazy_pool = sqlx::sqlite::SqlitePoolOptions::new()
        .connect_lazy("sqlite::memory:")
        .map_err(|err| AppError::Validation(err.to_string()))?;
    let reader = SpaceReader::new(lazy_pool);
    checked_main_tools(&space, reader)?;
    checked_starter_bots(&space)?;
    checked_skills(&space)?;
    checked_screens(&space)?;

    Ok(space)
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

const GIT_CLONE_TIMEOUT: Duration = Duration::from_secs(60);

pub(super) async fn clone_remote_git(source: &str, dest: &Path, timeout_duration: Duration) -> Result<()> {
    let mut command = Command::new("git");
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["clone", "--depth", "1", "--", source])
        .arg(dest)
        .kill_on_drop(true);
    let output = tokio::time::timeout(timeout_duration, command.output())
        .await
        .map_err(|_| {
            AppError::Validation(format!(
                "git clone timed out after {}s for `{source}`",
                timeout_duration.as_secs()
            ))
        })?
        .map_err(AppError::Io)?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(AppError::Validation(format!(
            "git clone failed for `{source}`: {stderr}"
        )));
    }
    Ok(())
}

pub async fn install_package_from_source(
    source: &str,
    spaces_dir: &Path,
) -> Result<(FolderSpace, PathBuf)> {
    let source = source.trim().to_owned();
    if source.is_empty() || source.starts_with('-') || source.chars().any(char::is_control) {
        return Err(AppError::Validation(
            "space install source must be a non-empty local path or git URL".into(),
        ));
    }

    let spaces_dir = spaces_dir.to_owned();
    let remote_git = is_remote_git_url(&source);
    let source_for_prep = source.clone();
    let spaces_dir_for_prep = spaces_dir.clone();

    let (staging, staged_pkg) = tokio::task::spawn_blocking(move || -> Result<_> {
        fs::create_dir_all(&spaces_dir_for_prep)?;
        let staging = tempfile::Builder::new()
            .prefix(".install-")
            .tempdir_in(&spaces_dir_for_prep)?;
        let staged_pkg = staging.path().join("pkg");

        if write_bundled_package(&source_for_prep, &staged_pkg)? {
            // Bundled package assets written to staging directory.
        } else if !remote_git {
            let src_path = Path::new(&source_for_prep);
            if !src_path.is_dir() {
                return Err(AppError::Validation(format!(
                    "space source `{source_for_prep}` is neither an existing directory nor an allowed git URL (https://, ssh://, git@)"
                )));
            }
            copy_dir_no_symlinks(src_path, &staged_pkg)?;
        }

        Ok((staging, staged_pkg))
    })
    .await
    .map_err(|err| AppError::Agent(format!("space install preparation task failed: {err}")))??;

    if remote_git {
        clone_remote_git(&source, &staged_pkg, GIT_CLONE_TIMEOUT).await?;
    }

    tokio::task::spawn_blocking(move || -> Result<(FolderSpace, PathBuf)> {
        let _staging = staging;
        if remote_git {
            let git_dir = staged_pkg.join(".git");
            if git_dir.exists() {
                fs::remove_dir_all(&git_dir)?;
            }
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
    })
    .await
    .map_err(|err| AppError::Agent(format!("space install finalization task failed: {err}")))?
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
