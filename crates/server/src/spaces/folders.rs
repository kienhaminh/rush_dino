//! Which local folders may become a Space, and the folder picker that offers them. Adding a
//! folder grants the bots write access to it, so the runtime home, the user's home and their
//! parents are refused.

use std::path::{Path, PathBuf};

use serde::Serialize;

use rushdino_common::{AppError, RefusalKind, Result};

/// A local folder the operator offers as a Space: an existing directory, stored canonical, that
/// is neither the runtime home, inside it, one of its parents, nor the user's home itself. Its
/// turns may write there, so this is a grant of write access.
pub fn validate_folder(
    raw_path: &str,
    runtime_home: &Path,
    user_home: Option<&Path>,
) -> Result<PathBuf> {
    if raw_path.is_empty() {
        return Err(AppError::Validation("Space folder path is required".into()));
    }
    let expanded = expand_home(raw_path, user_home);
    if !Path::new(expanded.as_ref()).is_absolute() {
        return Err(AppError::Validation(format!(
            "Space path `{raw_path}` must be an absolute path"
        )));
    }
    let canonical = Path::new(expanded.as_ref()).canonicalize().map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            AppError::Refused {
                kind: RefusalKind::Invalid,
                code: "space_folder_missing",
                message: format!("No folder was found at `{raw_path}`."),
            }
        } else {
            AppError::Validation(format!("Space path `{raw_path}` is invalid: {err}"))
        }
    })?;
    if !canonical.is_dir() {
        return Err(AppError::Validation(format!(
            "Space path `{raw_path}` must be an existing directory"
        )));
    }
    refuse_protected(&canonical, raw_path, runtime_home, user_home)?;
    Ok(canonical)
}

fn refuse_protected(
    canonical: &Path,
    raw_path: &str,
    runtime_home: &Path,
    user_home: Option<&Path>,
) -> Result<()> {
    let runtime_home = runtime_home.canonicalize()?;
    let user_home = user_home.and_then(|path| path.canonicalize().ok());
    if canonical.starts_with(&runtime_home)
        || runtime_home.starts_with(canonical)
        || user_home
            .as_deref()
            .is_some_and(|home| home.starts_with(canonical))
    {
        return Err(AppError::Validation(format!(
            "Space path `{raw_path}` overlaps the runtime home or is the user's home directory or one of its parents"
        )));
    }
    Ok(())
}

/// `~/…` resolved against `user_home`; any other path unchanged.
fn expand_home<'a>(raw: &'a str, user_home: Option<&Path>) -> std::borrow::Cow<'a, str> {
    match (raw.strip_prefix("~/"), user_home) {
        (Some(rest), Some(home)) => home.join(rest).to_string_lossy().into_owned().into(),
        _ => raw.into(),
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FolderEntry {
    pub name: String,
    pub path: String,
    pub is_git_repo: bool,
    pub selectable: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FolderBrowseResult {
    pub current_path: String,
    pub parent_path: Option<String>,
    pub home_path: Option<String>,
    pub can_select_current: bool,
    pub entries: Vec<FolderEntry>,
}

/// Lists subdirectories at `raw_path` (defaulting to `user_home`) for the Add Space dialog.
/// Hidden folders are omitted unless `show_hidden` is set; the runtime home is omitted and
/// protected folders (`user_home`, its parents, and `runtime_home`) are marked non-selectable.
pub fn browse_folders(
    raw_path: Option<&str>,
    runtime_home: &Path,
    user_home: Option<&Path>,
    show_hidden: bool,
) -> Result<FolderBrowseResult> {
    let target = match raw_path.map(str::trim).filter(|raw| !raw.is_empty()) {
        Some(raw) => {
            let expanded = expand_home(raw, user_home);
            let path = Path::new(expanded.as_ref());
            if !path.is_absolute() {
                return Err(AppError::Validation(format!(
                    "folder path `{raw}` must be an absolute path"
                )));
            }
            path.to_path_buf()
        }
        None => user_home
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("/")),
    };

    let canonical = target.canonicalize().map_err(|err| {
        AppError::Validation(format!(
            "folder path `{}` is invalid: {err}",
            target.display()
        ))
    })?;
    if !canonical.is_dir() {
        return Err(AppError::Validation(format!(
            "folder path `{}` must be an existing directory",
            target.display()
        )));
    }

    let current_path = canonical.to_string_lossy().into_owned();
    let parent_path = canonical
        .parent()
        .map(|parent| parent.to_string_lossy().into_owned());
    let home_canonical = user_home.and_then(|home| home.canonicalize().ok());
    let home_path = home_canonical
        .as_ref()
        .map(|home| home.to_string_lossy().into_owned());
    let runtime_canonical = runtime_home.canonicalize().ok();
    let can_select_current =
        refuse_protected(&canonical, &current_path, runtime_home, user_home).is_ok();

    let mut entries = Vec::new();
    for entry in std::fs::read_dir(&canonical)? {
        let Ok(entry) = entry else {
            continue;
        };
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        let Ok(child_canonical) = path.canonicalize() else {
            continue;
        };
        if runtime_canonical
            .as_ref()
            .is_some_and(|runtime| child_canonical.starts_with(runtime))
        {
            continue;
        }
        let child_path = child_canonical.to_string_lossy().into_owned();
        let selectable =
            refuse_protected(&child_canonical, &child_path, runtime_home, user_home).is_ok();
        let is_git_repo = child_canonical.join(".git").exists();
        entries.push(FolderEntry {
            name,
            path: child_path,
            is_git_repo,
            selectable,
        });
    }
    entries.sort_by_key(|entry| entry.name.to_ascii_lowercase());
    entries.truncate(250);

    Ok(FolderBrowseResult {
        current_path,
        parent_path,
        home_path,
        can_select_current,
        entries,
    })
}

#[cfg(test)]
#[path = "folders_tests.rs"]
mod tests;
