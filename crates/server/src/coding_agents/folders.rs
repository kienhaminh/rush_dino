//! The folders a shell may write in beyond its workspace.
use std::path::{Path, PathBuf};

use super::allowed_cwd;

#[cfg(test)]
#[path = "folders_tests.rs"]
mod tests;

/// `requested` as a folder a shell may write in: a project directory that is not a hidden
/// directory or `Library` under the user's `home`, where keys and start-up files live.
pub(crate) fn writable_folder(requested: &Path, home: &Path) -> Option<PathBuf> {
    let folder = allowed_cwd(requested, home).ok()?;
    let home = home.canonicalize().unwrap_or_else(|_| home.to_path_buf());
    let hidden = folder.strip_prefix(&home).is_ok_and(|inside| {
        inside.components().any(|part| {
            part.as_os_str()
                .to_str()
                .is_some_and(|name| name.starts_with('.') || name == "Library")
        })
    });
    (!hidden).then_some(folder)
}
