use std::{
    fs,
    path::{Component, Path, PathBuf},
};

use crate::orchestration::{PilotSetupError, PilotSetupErrorCode};

use super::error;

pub(super) fn validate_workspace_root(
    root: &Path,
    field: &'static str,
    errors: &mut Vec<PilotSetupError>,
) {
    if !root.is_absolute() {
        errors.push(error(
            PilotSetupErrorCode::InvalidPath,
            field,
            "The workspace root must be an absolute canonical path.",
        ));
        return;
    }
    let Ok(canonical) = fs::canonicalize(root) else {
        errors.push(error(
            PilotSetupErrorCode::PathNotFound,
            field,
            "The workspace root does not exist.",
        ));
        return;
    };
    if canonical != root {
        errors.push(error(
            PilotSetupErrorCode::InvalidPath,
            field,
            "The workspace root must be an absolute canonical path.",
        ));
        return;
    }
    if !canonical.is_dir() {
        errors.push(error(
            PilotSetupErrorCode::InvalidPath,
            field,
            "The workspace root must be a directory.",
        ));
        return;
    }
    if !is_repository_root(&canonical) {
        errors.push(error(
            PilotSetupErrorCode::NotRepositoryRoot,
            field,
            "The workspace root is not a repository root.",
        ));
    }
}

fn is_repository_root(root: &Path) -> bool {
    let git_marker = root.join(".git");
    let git_dir = if git_marker.is_dir() {
        git_marker
    } else if git_marker.is_file() {
        let Ok(contents) = fs::read_to_string(git_marker) else {
            return false;
        };
        let Some(path) = contents.trim().strip_prefix("gitdir:") else {
            return false;
        };
        let path = PathBuf::from(path.trim());
        let path = if path.is_absolute() {
            path
        } else {
            root.join(path)
        };
        let Ok(canonical) = fs::canonicalize(path) else {
            return false;
        };
        canonical
    } else {
        return false;
    };

    if !git_dir.join("HEAD").is_file() {
        return false;
    }
    if has_repo_storage(&git_dir) {
        return true;
    }

    // Linked worktrees keep HEAD in their private git directory and point to
    // shared objects/refs through a relative `commondir` file.
    let Ok(common_dir) = fs::read_to_string(git_dir.join("commondir")) else {
        return false;
    };
    let common_dir = PathBuf::from(common_dir.trim());
    let common_dir = if common_dir.is_absolute() {
        common_dir
    } else {
        git_dir.join(common_dir)
    };
    fs::canonicalize(common_dir)
        .map(|path| has_repo_storage(&path))
        .unwrap_or(false)
}

fn has_repo_storage(git_dir: &Path) -> bool {
    git_dir.join("objects").is_dir() && git_dir.join("refs").is_dir()
}

pub(super) fn validate_absolute_existing_path(
    path: &Path,
    require_directory: bool,
    field: &'static str,
    errors: &mut Vec<PilotSetupError>,
) {
    if !path.is_absolute() || path.as_os_str().is_empty() {
        errors.push(error(
            PilotSetupErrorCode::InvalidPath,
            field,
            "The configured path must be absolute.",
        ));
        return;
    }
    let Ok(canonical) = fs::canonicalize(path) else {
        errors.push(error(
            PilotSetupErrorCode::PathNotFound,
            field,
            "The configured path does not exist.",
        ));
        return;
    };
    if canonical != path {
        errors.push(error(
            PilotSetupErrorCode::InvalidPath,
            field,
            "The configured path must be canonical.",
        ));
        return;
    }
    let valid_type = if require_directory {
        canonical.is_dir()
    } else {
        canonical.is_file()
    };
    if !valid_type {
        errors.push(error(
            PilotSetupErrorCode::InvalidPath,
            field,
            "The configured path has an invalid file type.",
        ));
    }
}

pub(super) fn validate_relative_path(
    root: &Path,
    relative: &Path,
    require_exists: bool,
    require_directory: bool,
    field: &'static str,
    errors: &mut Vec<PilotSetupError>,
) {
    if relative.as_os_str().is_empty()
        || relative.is_absolute()
        || relative.components().any(|part| {
            matches!(
                part,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        errors.push(error(
            PilotSetupErrorCode::InvalidPath,
            field,
            "A workspace path must be relative and cannot traverse to a parent.",
        ));
        return;
    }

    let mut resolved = root.to_path_buf();
    let mut is_missing = false;
    for component in relative.components() {
        let Component::Normal(name) = component else {
            continue;
        };
        let candidate = resolved.join(name);
        match fs::symlink_metadata(&candidate) {
            Ok(_) => match fs::canonicalize(&candidate) {
                Ok(canonical) if canonical.starts_with(root) => resolved = canonical,
                Ok(_) => {
                    errors.push(error(
                        PilotSetupErrorCode::PathEscapesWorkspace,
                        field,
                        "A workspace path resolves outside the approved root.",
                    ));
                    return;
                }
                // Includes dangling symlinks. Reject these rather than treating
                // them as harmless paths that have not been created yet.
                Err(_) => {
                    errors.push(error(
                        PilotSetupErrorCode::PathNotFound,
                        field,
                        "A workspace path could not be resolved.",
                    ));
                    return;
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                is_missing = true;
                break;
            }
            Err(_) => {
                errors.push(error(
                    PilotSetupErrorCode::PathNotFound,
                    field,
                    "A workspace path could not be resolved.",
                ));
                return;
            }
        }
    }
    if require_exists && is_missing {
        errors.push(error(
            PilotSetupErrorCode::PathNotFound,
            field,
            "The configured working directory does not exist.",
        ));
        return;
    }
    if require_directory && !resolved.is_dir() {
        errors.push(error(
            PilotSetupErrorCode::InvalidPath,
            field,
            "The configured working directory must be a directory.",
        ));
    }
}
