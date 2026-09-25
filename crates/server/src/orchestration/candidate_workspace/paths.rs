use super::WorkspaceError;
use std::path::{Component, Path, PathBuf};

pub(super) fn validate_relative_path(value: &str) -> Result<PathBuf, WorkspaceError> {
    if value.is_empty() || value.contains('\0') {
        return Err(WorkspaceError::InputOutsideWorkspace);
    }
    let path = Path::new(value);
    if path.is_absolute()
        || path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(WorkspaceError::InputOutsideWorkspace);
    }
    Ok(path.to_path_buf())
}

pub(super) fn relative_slash(path: &Path) -> Result<String, WorkspaceError> {
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => {
                parts.push(part.to_str().ok_or(WorkspaceError::UnsupportedFileType)?)
            }
            _ => return Err(WorkspaceError::UnsupportedFileType),
        }
    }
    if parts.is_empty() {
        return Err(WorkspaceError::UnsupportedFileType);
    }
    Ok(parts.join("/"))
}

pub(super) fn validate_link_target(link_path: &Path, target: &Path) -> Result<(), WorkspaceError> {
    if target.as_os_str().is_empty() || target.is_absolute() {
        return Err(WorkspaceError::SymlinkEscapesWorkspace);
    }
    let mut resolved = link_path
        .parent()
        .ok_or(WorkspaceError::SymlinkEscapesWorkspace)?
        .components()
        .filter_map(|component| match component {
            Component::Normal(part) => Some(part.to_os_string()),
            _ => None,
        })
        .collect::<Vec<_>>();
    for component in target.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => resolved.push(part.to_os_string()),
            Component::ParentDir => {
                if resolved.pop().is_none() {
                    return Err(WorkspaceError::SymlinkEscapesWorkspace);
                }
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(WorkspaceError::SymlinkEscapesWorkspace);
            }
        }
    }
    Ok(())
}

// Lexical containment alone cannot account for a symlink followed by `..`.
// Require a resolvable target and check the filesystem's actual resolution.
pub(super) fn validate_resolved_link(root: &Path, link: &Path) -> Result<(), WorkspaceError> {
    let target = link
        .canonicalize()
        .map_err(|_| WorkspaceError::SymlinkEscapesWorkspace)?;
    let root = root
        .canonicalize()
        .map_err(|_| WorkspaceError::InvalidWorkspace)?;
    if !target.starts_with(&root) {
        return Err(WorkspaceError::SymlinkEscapesWorkspace);
    }
    if exclusion_reason(
        target
            .strip_prefix(&root)
            .map_err(|_| WorkspaceError::SymlinkEscapesWorkspace)?,
        target.is_dir(),
    )
    .is_some()
    {
        return Err(WorkspaceError::InputMissing);
    }
    Ok(())
}

#[cfg(test)]
#[path = "paths_tests.rs"]
mod tests;

pub(super) fn validate_required_inputs(
    root: &Path,
    workspace_inputs: &[PathBuf],
    declared_inputs: &[String],
) -> Result<Vec<String>, WorkspaceError> {
    let canonical_root = root
        .canonicalize()
        .map_err(|_| WorkspaceError::InvalidWorkspace)?;
    let mut paths = workspace_inputs
        .iter()
        .map(|path| {
            path.to_str()
                .ok_or(WorkspaceError::InputOutsideWorkspace)
                .and_then(validate_relative_path)
        })
        .collect::<Result<Vec<_>, _>>()?;
    paths.extend(
        declared_inputs
            .iter()
            .map(|input| {
                let path = if let Some(path) = input.strip_prefix("workspace:") {
                    path
                } else if input.contains(':') {
                    return Err(WorkspaceError::InputOutsideWorkspace);
                } else {
                    input.as_str()
                };
                validate_relative_path(path)
            })
            .collect::<Result<Vec<_>, _>>()?,
    );
    paths.sort();
    paths.dedup();
    let mut output = Vec::with_capacity(paths.len());
    for relative in paths {
        let relative_string = relative_slash(&relative)?;
        let candidate = root.join(&relative);
        let metadata =
            std::fs::symlink_metadata(&candidate).map_err(|_| WorkspaceError::InputMissing)?;
        if exclusion_reason(&relative, metadata.file_type().is_dir()).is_some() {
            return Err(WorkspaceError::InputMissing);
        }
        if metadata.file_type().is_symlink() {
            let target =
                std::fs::read_link(&candidate).map_err(|_| WorkspaceError::InputMissing)?;
            validate_link_target(&relative, &target)?;
        }
        let resolved = candidate
            .canonicalize()
            .map_err(|_| WorkspaceError::InputMissing)?;
        if !resolved.starts_with(&canonical_root) {
            return Err(WorkspaceError::InputOutsideWorkspace);
        }
        let resolved_relative = resolved
            .strip_prefix(&canonical_root)
            .map_err(|_| WorkspaceError::InputOutsideWorkspace)?;
        if exclusion_reason(resolved_relative, resolved.is_dir()).is_some() {
            return Err(WorkspaceError::InputMissing);
        }
        output.push(relative_string);
    }
    Ok(output)
}

pub(super) fn within_editable_scope(path: &Path, editable_paths: &[PathBuf]) -> bool {
    editable_paths
        .iter()
        .any(|allowed| path.starts_with(allowed))
}

pub(super) fn exclusion_reason(path: &Path, is_directory: bool) -> Option<String> {
    let components = path.components().collect::<Vec<_>>();
    for (index, component) in components.iter().enumerate() {
        let Component::Normal(name) = component else {
            continue;
        };
        let name = name.to_str()?.to_ascii_lowercase();
        let is_dir = index + 1 < components.len() || is_directory;
        if is_dir && is_build_cache_dir(&name) {
            return Some("build_cache".to_owned());
        }
        if !is_dir && is_secret_file(&name) {
            return Some("secret_file".to_owned());
        }
    }
    None
}

pub(super) fn inclusion_policy() -> &'static str {
    INCLUSION_POLICY
}

pub(super) fn exclusion_policy() -> &'static str {
    EXCLUSION_POLICY
}

fn is_build_cache_dir(name: &str) -> bool {
    matches!(
        name,
        "target"
            | "node_modules"
            | ".next"
            | ".turbo"
            | ".cache"
            | "__pycache__"
            | ".pytest_cache"
            | ".mypy_cache"
            | ".ruff_cache"
            | ".venv"
            | "venv"
            | "dist"
            | "build"
            | "coverage"
            | ".gradle"
    )
}

fn is_secret_file(name: &str) -> bool {
    let allowed_env_example = matches!(
        name,
        ".env.example" | ".env.sample" | ".env.template" | ".env.dist"
    );
    if (name == ".env" || name.starts_with(".env.")) && !allowed_env_example {
        return true;
    }
    if matches!(
        name,
        "credentials"
            | "credentials.toml"
            | "secrets"
            | "secrets.toml"
            | "id_rsa"
            | "id_ed25519"
            | "private_key"
            | "private.key"
    ) {
        return true;
    }
    [
        ".pem",
        ".key",
        ".p12",
        ".pfx",
        ".keystore",
        ".secret",
        ".token",
    ]
    .iter()
    .any(|extension| name.ends_with(extension))
}

pub(super) const INCLUSION_POLICY: &str =
    "Include every changed tracked path and every added regular file or symlink, including ignored and untracked files, unless an explicit secret or build-cache rule excludes it. Declared inputs must exist inside the worktree.";
pub(super) const EXCLUSION_POLICY: &str =
    "Exclude files named .env or .env.* except .env.example/.env.sample/.env.template/.env.dist, credentials/secrets files, common private-key formats and exact private-key names; prune directories named target, node_modules, .next, .turbo, .cache, __pycache__, .pytest_cache, .mypy_cache, .ruff_cache, .venv, venv, dist, build, coverage or .gradle. Record each excluded path. No other untracked path is omitted.";
