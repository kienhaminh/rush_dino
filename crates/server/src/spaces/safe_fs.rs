//! fd-verified file opening for Space files: a file is read only when the opened descriptor
//! itself is inside the Space folder.

use std::path::{Path, PathBuf};

use rushdino_common::{AppError, Result};

use super::files::is_git_dir;

/// Opens `target` safely for reading inside `root`:
/// 1. Opens with `O_NOFOLLOW_ANY` / `O_NOFOLLOW` + `O_NONBLOCK` and checks `is_file()`.
/// 2. Verifies the open fd's own kernel path (`F_GETPATH` on macOS, `/proc/self/fd` on Linux) stays inside `root`
///    (and optionally outside any `.git` segment).
/// 3. Rejects Unix hard links (`nlink() > 1`) whose other names may live outside `root`.
pub(crate) fn open_verified_file_inside(
    root: &Path,
    target: &Path,
    display_name: &str,
    reject_git: bool,
) -> Result<(std::fs::File, u64)> {
    let file = open_regular_file(target, true)
        .map_err(|_| AppError::Validation(format!("`{display_name}` is not a regular file")))?;
    if !opened_inside(&file, root, reject_git) {
        return Err(AppError::Validation(format!(
            "`{display_name}` leads outside the project folder"
        )));
    }
    let meta = file.metadata()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() > 1 {
            return Err(AppError::Validation(format!(
                "`{display_name}` is a hard link, which the panel does not open"
            )));
        }
    }
    Ok((file, meta.len()))
}

pub(crate) fn opened_inside(file: &std::fs::File, root: &Path, reject_git: bool) -> bool {
    let Some(path) = open_path(file) else {
        return false;
    };
    path.strip_prefix(root).is_ok_and(|rel| {
        !reject_git || rel.components().all(|c| {
            matches!(
                c,
                std::path::Component::Normal(part) if !is_git_dir(part.to_str().unwrap_or_default())
            )
        })
    })
}

#[cfg(target_os = "macos")]
fn open_path(file: &std::fs::File) -> Option<PathBuf> {
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    let mut buf = vec![0u8; libc::PATH_MAX as usize];
    // SAFETY: `F_GETPATH` writes a NUL-terminated path of at most `PATH_MAX` bytes into `buf`.
    let rc = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPATH, buf.as_mut_ptr()) };
    if rc == -1 {
        return None;
    }
    let len = buf.iter().position(|&b| b == 0)?;
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(&buf[..len])))
}

#[cfg(target_os = "linux")]
fn open_path(file: &std::fs::File) -> Option<PathBuf> {
    use std::os::fd::AsRawFd;
    std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).ok()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn open_path(_: &std::fs::File) -> Option<PathBuf> {
    None
}

pub(crate) fn open_regular_file(
    path: &Path,
    strict_ancestors: bool,
) -> std::io::Result<std::fs::File> {
    let _ = strict_ancestors;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        #[cfg(target_os = "macos")]
        let flags = if strict_ancestors {
            libc::O_NOFOLLOW_ANY | libc::O_NONBLOCK
        } else {
            libc::O_NOFOLLOW | libc::O_NONBLOCK
        };
        #[cfg(not(target_os = "macos"))]
        let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
        options.custom_flags(flags);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a file",
        ));
    }
    Ok(file)
}
