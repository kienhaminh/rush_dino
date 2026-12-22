//! Shared path validation and upload naming.
use rushdino_common::{AppError, Result};
use std::path::{Component, Path, PathBuf};
/// RushDino's own folder inside a Space (trash); never listed and never named by a request.
pub const RUNTIME_DIR: &str = ".rushdino";
pub(crate) fn is_git_dir(name: &str) -> bool {
    name.eq_ignore_ascii_case(".git")
}
fn invalid(raw: &str) -> AppError {
    AppError::Validation(format!("`{raw}` is not a path inside the Space"))
}

/// A path a client or bot may name: relative, `/`-separated, without `.`/`..` steps, never inside
/// a `.git` folder (compared without case, as macOS folders are) nor RushDino's `.rushdino`.
pub fn safe_relative_path(raw: &str) -> Result<PathBuf> {
    // Path::components discards interior and trailing "." steps.
    if raw.is_empty()
        || raw.len() > 4096
        || raw.contains(['\0', '\\'])
        || raw.split('/').any(|part| part == ".")
    {
        return Err(invalid(raw));
    }
    let mut clean = PathBuf::new();
    for component in Path::new(raw).components() {
        match component {
            Component::Normal(part) if !is_git_dir(part.to_str().unwrap_or_default()) => {
                clean.push(part)
            }
            _ => return Err(invalid(raw)),
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(invalid(raw));
    }
    if clean
        .components()
        .any(|part| part.as_os_str().eq_ignore_ascii_case(RUNTIME_DIR))
    {
        return Err(AppError::Validation(format!(
            "`{raw}` is inside RushDino's own folder"
        )));
    }
    Ok(clean)
}

/// A relative path as stored and returned: checked by [`safe_relative_path`], `/`-separated.
pub fn clean_path(raw: &str) -> Result<String> {
    let rel = safe_relative_path(raw.trim().trim_end_matches('/'))?;
    Ok(rel
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/"))
}

pub(crate) fn free_name(dir: &Path, name: &str) -> std::io::Result<String> {
    match std::fs::symlink_metadata(dir.join(name)) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(name.to_owned()),
        Ok(_) => {}
        Err(err) => return Err(err),
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (name, String::new()),
    };
    for n in 2u64.. {
        let suffix = format!(" {n}{ext}");
        if suffix.len() >= 255 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "file name is too long to disambiguate",
            ));
        }
        let max_stem = 255 - suffix.len();
        let trimmed_stem = if stem.len() > max_stem {
            &stem[..stem.floor_char_boundary(max_stem)]
        } else {
            stem
        };
        let candidate = format!("{trimmed_stem}{suffix}");
        match std::fs::symlink_metadata(dir.join(&candidate)) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(candidate),
            Ok(_) => continue,
            Err(err) => return Err(err),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "could not find a free file name",
    ))
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod tests;
