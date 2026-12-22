//! fd-verified file opening for Space files: a file is read only when the opened descriptor
//! itself is inside the Space folder.

use std::path::{Component, Path, PathBuf};

use rushdino_common::{AppError, Result};

use super::files::is_git_dir;

/// Opens `target` safely for reading inside `root`:
/// 1. On Unix, walks each component inside canonicalized `root` via `openat(..., O_NOFOLLOW | O_DIRECTORY)`
///    so ancestor symlinks above `root` never cause false rejections while symlinks inside `root`
///    are always refused on both Linux and macOS.
/// 2. Verifies the open fd's own kernel path (`F_GETPATH` on macOS, `/proc/self/fd` on Linux,
///    `GetFinalPathNameByHandleW` on Windows) stays inside canonicalized `root`
///    (and optionally outside any `.git` segment).
/// 3. Rejects hard links (`nlink > 1`) whose other names may live outside `root`.
pub(crate) fn open_verified_file_inside(
    root: &Path,
    target: &Path,
    display_name: &str,
    reject_git: bool,
) -> Result<(std::fs::File, u64)> {
    let canonical_root = root.canonicalize().map_err(|_| {
        AppError::Validation(format!("`{display_name}` leads outside the Space folder"))
    })?;
    #[cfg(unix)]
    let file = open_inside_unix(&canonical_root, root, target, display_name, reject_git)?;
    #[cfg(not(unix))]
    let file = open_regular_file(target, true)
        .map_err(|_| AppError::Validation(format!("`{display_name}` is not a regular file")))?;
    if !opened_inside(&file, &canonical_root, reject_git) {
        return Err(AppError::Validation(format!(
            "`{display_name}` leads outside the Space folder"
        )));
    }
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(AppError::Validation(format!(
            "`{display_name}` is not a regular file"
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() > 1 {
            return Err(AppError::Validation(format!(
                "`{display_name}` is a hard link, which a Space does not open"
            )));
        }
    }
    #[cfg(windows)]
    {
        if has_multiple_links(&file) != Some(false) {
            return Err(AppError::Validation(format!(
                "`{display_name}` is a hard link, which a Space does not open"
            )));
        }
    }
    Ok((file, meta.len()))
}

#[cfg(unix)]
fn open_inside_unix(
    canonical_root: &Path,
    raw_root: &Path,
    target: &Path,
    display_name: &str,
    reject_git: bool,
) -> Result<std::fs::File> {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;

    let rel = target
        .strip_prefix(canonical_root)
        .or_else(|_| target.strip_prefix(raw_root))
        .map_err(|_| {
            AppError::Validation(format!("`{display_name}` leads outside the Space folder"))
        })?;
    let mut components = Vec::new();
    for component in rel.components() {
        match component {
            Component::Normal(part) => {
                if reject_git && is_git_dir(part.to_str().unwrap_or_default()) {
                    return Err(AppError::Validation(format!(
                        "`{display_name}` leads outside the Space folder"
                    )));
                }
                let c_part = CString::new(part.as_bytes()).map_err(|_| {
                    AppError::Validation(format!("`{display_name}` is not a regular file"))
                })?;
                components.push(c_part);
            }
            _ => {
                return Err(AppError::Validation(format!(
                    "`{display_name}` leads outside the Space folder"
                )));
            }
        }
    }
    let Some((last, dirs)) = components.split_last() else {
        return Err(AppError::Validation(format!(
            "`{display_name}` is not a regular file"
        )));
    };
    let root_c = CString::new(canonical_root.as_os_str().as_bytes()).map_err(|_| {
        AppError::Validation(format!("`{display_name}` leads outside the Space folder"))
    })?;
    // SAFETY: `root_c` is a valid NUL-terminated path; the returned fd is owned by `OwnedFd`.
    let raw_root_fd = unsafe {
        libc::open(
            root_c.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    };
    if raw_root_fd < 0 {
        return Err(AppError::Validation(format!(
            "`{display_name}` is not a regular file"
        )));
    }
    let mut dir_fd = unsafe { OwnedFd::from_raw_fd(raw_root_fd) };
    for dir_name in dirs {
        // SAFETY: `dir_fd` is a valid open directory fd and `dir_name` is NUL-terminated.
        let next_fd = unsafe {
            libc::openat(
                dir_fd.as_raw_fd(),
                dir_name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if next_fd < 0 {
            return Err(AppError::Validation(format!(
                "`{display_name}` leads outside the Space folder"
            )));
        }
        dir_fd = unsafe { OwnedFd::from_raw_fd(next_fd) };
    }
    // SAFETY: `dir_fd` is a valid open directory fd and `last` is NUL-terminated.
    let file_fd = unsafe {
        libc::openat(
            dir_fd.as_raw_fd(),
            last.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    if file_fd < 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ELOOP) {
            return Err(AppError::Validation(format!(
                "`{display_name}` leads outside the Space folder"
            )));
        }
        return Err(AppError::Validation(format!(
            "`{display_name}` is not a regular file"
        )));
    }
    Ok(std::fs::File::from(unsafe {
        OwnedFd::from_raw_fd(file_fd)
    }))
}

fn component_eq(a: Component<'_>, b: Component<'_>) -> bool {
    #[cfg(any(target_os = "macos", windows))]
    {
        match (a, b) {
            (Component::Normal(x), Component::Normal(y)) => match (x.to_str(), y.to_str()) {
                (Some(xs), Some(ys)) => xs.to_lowercase() == ys.to_lowercase(),
                _ => x == y,
            },
            (Component::Prefix(x), Component::Prefix(y)) => {
                match (x.as_os_str().to_str(), y.as_os_str().to_str()) {
                    (Some(xs), Some(ys)) => xs.eq_ignore_ascii_case(ys),
                    _ => x == y,
                }
            }
            _ => a == b,
        }
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        a == b
    }
}

fn strip_prefix_components(path: &Path, root: &Path) -> Option<PathBuf> {
    let mut path_comps = path.components();
    for root_comp in root.components() {
        let next = path_comps.next()?;
        if !component_eq(next, root_comp) {
            return None;
        }
    }
    Some(path_comps.as_path().to_path_buf())
}

pub(crate) fn opened_inside(file: &std::fs::File, root: &Path, reject_git: bool) -> bool {
    let Some(path) = open_path(file) else {
        return false;
    };
    let Ok(canonical_root) = root.canonicalize() else {
        return false;
    };
    strip_prefix_components(&path, &canonical_root).is_some_and(|rel| {
        !reject_git
            || rel.components().all(|c| {
                matches!(
                    c,
                    Component::Normal(part) if !is_git_dir(part.to_str().unwrap_or_default())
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

#[cfg(windows)]
mod win32 {
    use std::ffi::c_void;

    pub const FILE_NAME_NORMALIZED: u32 = 0x0;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct FileTime {
        pub low_date_time: u32,
        pub high_date_time: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct ByHandleFileInformation {
        pub file_attributes: u32,
        pub creation_time: FileTime,
        pub last_access_time: FileTime,
        pub last_write_time: FileTime,
        pub volume_serial_number: u32,
        pub file_size_high: u32,
        pub file_size_low: u32,
        pub number_of_links: u32,
        pub file_index_high: u32,
        pub file_index_low: u32,
    }

    extern "system" {
        pub fn GetFinalPathNameByHandleW(
            h_file: *mut c_void,
            lpsz_file_path: *mut u16,
            cch_file_path: u32,
            dw_flags: u32,
        ) -> u32;
        pub fn GetFileInformationByHandle(
            h_file: *mut c_void,
            lp_file_information: *mut ByHandleFileInformation,
        ) -> i32;
    }
}

#[cfg(windows)]
fn open_path(file: &std::fs::File) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::io::AsRawHandle;
    let handle = file.as_raw_handle();
    // SAFETY: passing null/0 queries the required buffer size including NUL terminator.
    let needed = unsafe {
        win32::GetFinalPathNameByHandleW(
            handle,
            std::ptr::null_mut(),
            0,
            win32::FILE_NAME_NORMALIZED,
        )
    };
    if needed == 0 {
        return None;
    }
    let mut buf = vec![0u16; needed as usize];
    // SAFETY: `buf` has space for `needed` UTF-16 code units.
    let len = unsafe {
        win32::GetFinalPathNameByHandleW(
            handle,
            buf.as_mut_ptr(),
            needed,
            win32::FILE_NAME_NORMALIZED,
        )
    };
    if len == 0 || len >= needed {
        return None;
    }
    Some(PathBuf::from(std::ffi::OsString::from_wide(
        &buf[..len as usize],
    )))
}

#[cfg(windows)]
fn has_multiple_links(file: &std::fs::File) -> Option<bool> {
    use std::os::windows::io::AsRawHandle;
    let mut info = win32::ByHandleFileInformation::default();
    // SAFETY: `file` holds a valid handle and `info` is properly aligned and initialized.
    let ok = unsafe { win32::GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
    if ok == 0 {
        return None;
    }
    Some(info.number_of_links > 1)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn open_path(_: &std::fs::File) -> Option<PathBuf> {
    None
}

#[cfg(not(unix))]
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn open_verified_file_inside_allows_ancestor_symlink_and_blocks_internal_links() {
        let dir = tempfile::tempdir().unwrap();
        let real_root = dir.path().join("real-space");
        let sub = real_root.join("docs");
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::create_dir_all(real_root.join(".git")).unwrap();

        let good = sub.join("note.md");
        let secret = outside.join("secret.txt");
        let git_cfg = real_root.join(".git/config");
        std::fs::write(&good, "ok").unwrap();
        std::fs::write(&secret, "no").unwrap();
        std::fs::write(&git_cfg, "git").unwrap();

        // Ancestor symlink above `root` must work.
        let alias_parent = dir.path().join("alias");
        std::os::unix::fs::symlink(dir.path(), &alias_parent).unwrap();
        let aliased_root = alias_parent.join("real-space");
        let aliased_good = aliased_root.join("docs/note.md");
        let (file, size) =
            open_verified_file_inside(&aliased_root, &aliased_good, "docs/note.md", true).unwrap();
        assert_eq!(size, 2);
        assert!(opened_inside(&file, &aliased_root, true));

        // Symlink inside `root` (both file and intermediate dir) must be rejected.
        let sym_file = sub.join("link.md");
        std::os::unix::fs::symlink(&secret, &sym_file).unwrap();
        assert!(open_verified_file_inside(&real_root, &sym_file, "docs/link.md", true).is_err());

        let sym_dir = real_root.join("linked-dir");
        std::os::unix::fs::symlink(&outside, &sym_dir).unwrap();
        assert!(open_verified_file_inside(
            &real_root,
            &sym_dir.join("secret.txt"),
            "linked-dir/secret.txt",
            true
        )
        .is_err());

        // Hard link (`nlink > 1`) must be rejected.
        let hard = sub.join("hard.txt");
        std::fs::hard_link(&secret, &hard).unwrap();
        assert!(open_verified_file_inside(&real_root, &hard, "docs/hard.txt", true).is_err());

        // `.git` must be rejected when `reject_git` is true.
        assert!(open_verified_file_inside(&real_root, &git_cfg, ".git/config", true).is_err());
        assert!(open_verified_file_inside(&real_root, &git_cfg, ".git/config", false).is_ok());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn opened_inside_is_case_insensitive_on_macos() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("MySpace");
        std::fs::create_dir_all(&root).unwrap();
        let target = root.join("Note.md");
        std::fs::write(&target, "hi").unwrap();
        let (file, _) = open_verified_file_inside(&root, &target, "Note.md", true).unwrap();
        // Verify with differently cased path if filesystem is case-insensitive.
        let lower_root = dir.path().join("myspace");
        if lower_root.exists() {
            assert!(opened_inside(&file, &lower_root, true));
        }
    }
}
