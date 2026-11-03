use std::{
    fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use rushdino_common::{AppError, Result};

use super::{
    scan::{git, list, measure, snapshot, Listing},
    unsupported, Limits, Snapshot,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForkMethod {
    Empty,
    Clone,
    GitWorktree,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fork {
    pub source: Option<PathBuf>,
    pub copy: PathBuf,
    pub method: ForkMethod,
}

/// Copies `source` to `copy` (which must not exist) and returns the copy's
/// base snapshot. Without a source, `copy` starts empty. Blocking.
pub fn fork(source: Option<&Path>, copy: &Path, limits: Limits) -> Result<(Fork, Snapshot)> {
    let parent = copy
        .parent()
        .ok_or_else(|| AppError::Agent(format!("no parent for {}", copy.display())))?;
    fs::create_dir_all(parent)?;
    let Some(source) = source else {
        fs::create_dir(copy)?;
        let fork = Fork {
            source: None,
            copy: copy.to_path_buf(),
            method: ForkMethod::Empty,
        };
        return Ok((fork, Snapshot::default()));
    };
    let source = source.canonicalize()?;
    let measured = measure(&source, limits)?;
    let method = match clone_tree(&source, copy)? {
        true => ForkMethod::Clone,
        false if measured.git => {
            git_worktree(&source, copy)?;
            ForkMethod::GitWorktree
        }
        false => {
            return Err(unsupported(format!(
                "{} is on a volume without APFS clones and is not a Git repository",
                source.display()
            )))
        }
    };
    let fork = Fork {
        source: Some(source),
        copy: copy.to_path_buf(),
        method,
    };
    match snapshot(copy) {
        Ok(base) => Ok((fork, base)),
        Err(error) => {
            remove(&fork);
            Err(error)
        }
    }
}

/// Removes the copy; safe to call when it is already gone.
pub fn remove(fork: &Fork) {
    if let Err(error) = fs::remove_dir_all(&fork.copy) {
        if error.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!(copy = %fork.copy.display(), %error, "copy removal failed");
        }
    }
    if let (ForkMethod::GitWorktree, Some(source)) = (fork.method, &fork.source) {
        if let Err(error) = git(source, &["worktree", "prune"]) {
            tracing::warn!(source = %source.display(), %error, "worktree prune failed");
        }
    }
}

#[cfg(target_os = "macos")]
const CLONE_NOFOLLOW: u32 = 0x0001;

/// `false` when the volume does not support clones.
#[cfg(target_os = "macos")]
fn clone_tree(source: &Path, copy: &Path) -> Result<bool> {
    use std::os::unix::ffi::OsStrExt;
    let c_path = |p: &Path| {
        std::ffi::CString::new(p.as_os_str().as_bytes())
            .map_err(|_| AppError::Validation(format!("{} contains a NUL byte", p.display())))
    };
    let (src, dst) = (c_path(source)?, c_path(copy)?);
    // SAFETY: both pointers are valid NUL-terminated strings for the call.
    if unsafe { libc::clonefile(src.as_ptr(), dst.as_ptr(), CLONE_NOFOLLOW) } == 0 {
        return Ok(true);
    }
    let error = std::io::Error::last_os_error();
    if copy.exists() {
        fs::remove_dir_all(copy)?;
    }
    match error.raw_os_error() {
        Some(libc::ENOTSUP) => Ok(false),
        Some(libc::EXDEV) => Err(unsupported(format!(
            "{} is on another volume than the RushDino home, so it cannot be cloned",
            source.display()
        ))),
        _ => Err(unsupported(format!(
            "cannot clone {}: {error}",
            source.display()
        ))),
    }
}

#[cfg(not(target_os = "macos"))]
fn clone_tree(_source: &Path, _copy: &Path) -> Result<bool> {
    Ok(false)
}

/// A detached worktree at `HEAD` overlaid with the source's current manifested files.
fn git_worktree(source: &Path, copy: &Path) -> Result<()> {
    let top = git(source, &["rev-parse", "--show-toplevel"])?;
    if Path::new(String::from_utf8_lossy(&top.stdout).trim()) != source {
        return Err(unsupported(format!(
            "{} is on a volume without APFS clones and is not the top of its Git repository",
            source.display()
        )));
    }
    let copy_arg = copy.to_string_lossy();
    let added = git(source, &["worktree", "add", "--detach", &copy_arg, "HEAD"])?;
    if !added.status.success() {
        return Err(unsupported(format!(
            "cannot add a worktree for {}: {}",
            source.display(),
            String::from_utf8_lossy(&added.stderr).trim()
        )));
    }
    let overlay = || -> Result<()> {
        let Listing { manifested, .. } = list(source)?;
        for path in list(copy)?.manifested.difference(&manifested) {
            fs::remove_file(copy.join(path))?;
        }
        for path in &manifested {
            let (from, to) = (source.join(path), copy.join(path));
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent)?;
            }
            if fs::symlink_metadata(&to).is_ok() {
                fs::remove_file(&to)?;
            }
            if fs::symlink_metadata(&from)?.file_type().is_symlink() {
                rushdino_common::platform_fs::symlink(fs::read_link(&from)?, &to)?;
            } else {
                fs::copy(&from, &to)?;
            }
        }
        Ok(())
    };
    overlay().inspect_err(|_| {
        remove(&Fork {
            source: Some(source.to_path_buf()),
            copy: copy.to_path_buf(),
            method: ForkMethod::GitWorktree,
        })
    })
}
