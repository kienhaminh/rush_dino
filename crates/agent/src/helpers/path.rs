use std::path::{Component, Path, PathBuf};

use rushdino_common::security::validation::validate_path;

fn canonical_root_and_join(root: &Path, raw: &str) -> Result<(PathBuf, PathBuf), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("path must not be empty".to_owned());
    }
    let canonical_root = root
        .canonicalize()
        .map_err(|e| format!("failed to resolve workspace root '{}': {e}", root.display()))?;
    let input = Path::new(trimmed);
    let joined = if input.is_absolute() {
        input.to_path_buf()
    } else {
        canonical_root.join(input)
    };
    Ok((canonical_root, joined))
}

/// Resolves an existing path and verifies that it stays inside `root` via `rushdino-common::security`.
pub(crate) fn resolve_existing(root: &Path, raw: &str) -> Result<PathBuf, String> {
    let (canonical_root, candidate) = canonical_root_and_join(root, raw)?;
    let trimmed = raw.trim();
    validate_path(&candidate, &[canonical_root])
        .map_err(|e| format!("path '{trimmed}' rejected: {e}"))
}

/// Resolves a target file path for writing inside `root`, allowing missing nested subdirectories.
pub(crate) fn resolve_for_write(root: &Path, raw: &str) -> Result<PathBuf, String> {
    let (canonical_root, joined) = canonical_root_and_join(root, raw)?;
    let trimmed = raw.trim();

    // Normalize lexical `.` / `..` components and ensure we never climb above `canonical_root`.
    let mut normalized = PathBuf::new();
    for comp in joined.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() {
                    return Err(format!("path '{trimmed}' escapes workspace root"));
                }
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    if !normalized.starts_with(&canonical_root) || normalized == canonical_root {
        return Err(format!("path '{trimmed}' escapes workspace root"));
    }

    // Validate the nearest existing ancestor with `rushdino-common::security` (also blocks symlink escapes).
    let mut ancestor = normalized.as_path();
    let mut tail = Vec::new();
    while !ancestor.exists() {
        let Some(name) = ancestor.file_name() else {
            return Err(format!("path '{trimmed}' has no existing parent directory"));
        };
        tail.push(name.to_os_string());
        let Some(parent) = ancestor.parent() else {
            return Err(format!("path '{trimmed}' escapes workspace root"));
        };
        ancestor = parent;
    }

    let mut result = validate_path(ancestor, &[canonical_root])
        .map_err(|e| format!("path '{trimmed}' escapes workspace root: {e}"))?;
    for part in tail.into_iter().rev() {
        result.push(part);
    }
    Ok(result)
}

/// Resolves a path relative to `root` or absolute anywhere on the machine (expanding `~/`),
/// canonicalizing symlinks via the sandbox helper without restricting to `root`.
pub(crate) fn resolve_machine_path(root: &Path, raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("path must not be empty".to_owned());
    }
    let expanded = expand_tilde(trimmed);
    let joined = if expanded.is_absolute() {
        expanded
    } else {
        let base = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        base.join(expanded)
    };
    Ok(crate::sandbox::canonicalize_path(&joined))
}

fn expand_tilde(raw: &str) -> PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    if raw == "~"
        && let Some(home) = home
    {
        return home;
    }
    if let Some(rest) = raw.strip_prefix("~/")
        && let Some(home) = home
    {
        return home.join(rest);
    }
    #[cfg(windows)]
    if let Some(rest) = raw.strip_prefix("~\\")
        && let Some(home) = home
    {
        return home.join(rest);
    }
    PathBuf::from(raw)
}

/// Formats `path` relative to canonical `root` when possible for concise tool outputs.
pub(crate) fn display_relative(root: &Path, path: &Path) -> String {
    if let Ok(canonical_root) = root.canonicalize()
        && let Ok(rel) = path.strip_prefix(&canonical_root)
    {
        return rel.display().to_string();
    }
    path.display().to_string()
}
