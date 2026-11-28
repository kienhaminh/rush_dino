use std::path::Path;

use rushdino_common::{AppError, Result};

const PROTECTED_READ_STATE: [&str; 6] = [
    "credentials.toml",
    "data.db",
    "data.db-wal",
    "data.db-shm",
    "data.db-journal",
    ".locks",
];

/// Files holding private credentials: `read` refuses them, so `edit` and
/// `write` need no prior read and never echo their content.
pub fn is_credentials_file(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    name == "credentials.toml" || name == ".env" || name.starts_with(".env.")
}

/// Whether `path` points at protected runtime secrets, SQLite state, or lockfiles under `runtime_home`.
pub fn is_protected_runtime_read(path: &Path, runtime_home: &Path) -> bool {
    let home = runtime_home
        .canonicalize()
        .unwrap_or_else(|_| runtime_home.to_path_buf());
    let candidate = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    PROTECTED_READ_STATE.iter().any(|name| {
        let protected = home.join(name);
        let protected_canon = protected.canonicalize().unwrap_or(protected);
        candidate == protected_canon
            || candidate.starts_with(&protected_canon)
            || path == home.join(name)
            || path.starts_with(home.join(name))
            || same_file(path, &protected_canon)
    })
}

/// Whether in-process file tools (`read`, `grep`, `glob`) must deny access to `path`.
/// Canonicalizes `path` when possible so symlinks cannot disguise credential or runtime files.
pub fn is_read_denied(path: &Path, runtime_home: &Path) -> bool {
    if is_credentials_file(path) || is_protected_runtime_read(path, runtime_home) {
        return true;
    }
    if let Ok(canonical) = path.canonicalize() {
        return is_credentials_file(&canonical)
            || is_protected_runtime_read(&canonical, runtime_home);
    }
    false
}

/// Core files directly under `runtime_home` enforce prompt character limits on save.
pub(crate) fn check_core_file_size(path: &Path, runtime_home: &Path, content: &str) -> Result<()> {
    let home = runtime_home
        .canonicalize()
        .unwrap_or_else(|_| runtime_home.to_path_buf());
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    let parent_canon = parent
        .canonicalize()
        .unwrap_or_else(|_| parent.to_path_buf());
    if parent_canon != home && !same_file(parent, &home) {
        return Ok(());
    }
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return Ok(());
    };
    rushdino_common::core_files::check_size(name, content)
}

/// Runtime configuration is operator-owned, even when a workspace contains it.
pub(crate) fn protect_runtime_config(path: &Path, runtime_home: &Path) -> Result<()> {
    let home = runtime_home
        .canonicalize()
        .unwrap_or_else(|_| runtime_home.to_path_buf());
    for name in ["config.toml", "config.tmp", "config.lock", "credentials.toml"] {
        let protected = home.join(name);
        if path == protected
            || protected
                .canonicalize()
                .is_ok_and(|resolved| path == resolved)
            || same_file(path, &protected)
        {
            return Err(AppError::Validation(
                "runtime configuration is operator-owned".to_owned(),
            ));
        }
    }
    Ok(())
}

#[cfg(unix)]
fn same_file(first: &Path, second: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(first), std::fs::metadata(second)) {
        (Ok(first), Ok(second)) => first.dev() == second.dev() && first.ino() == second.ino(),
        _ => false,
    }
}

#[cfg(not(unix))]
fn same_file(_first: &Path, _second: &Path) -> bool {
    false
}
