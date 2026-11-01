//! The folders a shell may write in beyond its workspace (ADR 0018).
use std::path::{Path, PathBuf};

use rushdino_common::init;

#[cfg(test)]
#[path = "writable_folders_tests.rs"]
mod tests;

/// `requested` as a folder a shell may write in: a project directory (not `/`, the user's `home`
/// or one of its ancestors, or RushDino's own data) that is not a hidden directory or `Library`
/// under the home, where keys and start-up files live.
pub(crate) fn writable_folder(requested: &Path, home: &Path) -> Option<PathBuf> {
    let folder = requested.canonicalize().ok().filter(|path| path.is_dir())?;
    let home = home.canonicalize().unwrap_or_else(|_| home.to_path_buf());
    if folder.parent().is_none()
        || home.starts_with(&folder)
        || folder.starts_with(init::canonical_home_dir())
    {
        return None;
    }
    let hidden = folder.strip_prefix(&home).is_ok_and(|inside| {
        inside.components().any(|part| {
            part.as_os_str()
                .to_str()
                .is_some_and(|name| name.starts_with('.') || name == "Library")
        })
    });
    (!hidden).then_some(folder)
}
