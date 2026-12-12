//! The OS guard on the shells bots start, on Linux: the promise of the macOS profile in
//! [`crate::shell_guard`] (everything is allowed except the runtime home's private state and the
//! operator's credential stores, and the configuration stays read-only) built from Landlock
//! rules.
//!
//! Landlock only grants, so "everything but the private paths" is granted piecewise: a folder
//! that holds a private path (the runtime home and every folder above it) gets no rule of its
//! own; each of its entries gets one, except the private ones. The same goes for the folders
//! that hold a credential store (`~/.aws`, a browser profile). What follows from that:
//! - an entry created later right inside such a folder has no rights for the command that runs
//!   then: bots cannot add files at the top of the runtime home or of the folders above it, and
//!   nothing can move or replace the runtime home;
//! - folder names can still be listed everywhere (listing is granted beneath `/`), so a bot sees
//!   the names inside `updates/` but cannot open them;
//! - before Linux 6.2 (Landlock ABI 2) the guard cannot stop `truncate(2)` on a private file;
//! - commands run with `no_new_privs`, so set-user-ID programs such as `sudo` do not elevate.
use std::{
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    os::unix::{ffi::OsStrExt, fs::FileTypeExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Stdio,
    sync::OnceLock,
};

use landlock::{
    Access, AccessFs, BitFlags, CompatLevel, Compatible, PathBeneath, PathFd, Ruleset, RulesetAttr,
    RulesetCreated, RulesetCreatedAttr, ABI,
};

use crate::shell_guard::{RUNTIME_PRIVATE, SHELL_PRIVATE, SHELL_READ_ONLY};

/// Without ABI 2 every rename across folders is refused, which breaks ordinary commands.
const ABI_REQUIRED: ABI = ABI::V2;
/// The newest rights this guard is tested with; a newer kernel enforces these, an older one the
/// subset it knows.
const ABI_TARGET: ABI = ABI::V5;

/// What a path below a split folder gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grant {
    /// Everything the ruleset handles.
    Full,
    /// Reading, listing and executing.
    ReadOnly,
}

/// The rules for a bot's shell under `runtime_home`, outermost first: each path that gets a rule
/// and what it gets. `user_home` is the operator's home, whose credential stores
/// ([`crate::shell_guard::credential_stores`]) get no rule either. Paths are real (symlinks
/// resolved), since Landlock checks real paths.
pub fn plan(
    runtime_home: &Path,
    user_home: Option<&Path>,
) -> Result<Vec<(PathBuf, Grant)>, String> {
    let home = runtime_home
        .canonicalize()
        .map_err(|error| format!("{}: {error}", runtime_home.display()))?;
    if home.parent().is_none() {
        return Err("the runtime home cannot be the root folder".to_owned());
    }
    // A store that does not exist holds nothing, and a bot cannot create it: the folder it
    // would go in is split, and new entries in a split folder get no rights.
    let closed = user_home
        .map(crate::shell_guard::credential_stores)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|store| store.canonicalize().ok())
        .filter(|store| store.parent().is_some())
        .collect();
    let targets = Targets { home, closed };
    let mut rules = Vec::new();
    split(Path::new("/"), &targets, &mut rules);
    Ok(rules)
}

/// The paths a plan keeps from bot shells.
struct Targets {
    /// The runtime home, whose private entries get no rule and whose configuration is read-only.
    home: PathBuf,
    /// Credential stores outside it, which get no rule.
    closed: Vec<PathBuf>,
}

impl Targets {
    /// What `path` gets when it is one of the targets themselves.
    fn grant(&self, path: &Path) -> Option<Option<Grant>> {
        if self.closed.iter().any(|store| store == path) {
            return Some(None);
        }
        if path.parent() != Some(self.home.as_path()) {
            return None;
        }
        let name = path.file_name()?.to_string_lossy();
        // The database by any of its names: the WAL, shared memory, journal and backups.
        if name.starts_with("data.db")
            || RUNTIME_PRIVATE
                .iter()
                .chain(&SHELL_PRIVATE)
                .any(|private| *private == name)
        {
            return Some(None);
        }
        SHELL_READ_ONLY
            .contains(&name.as_ref())
            .then_some(Some(Grant::ReadOnly))
    }

    /// Whether a target lies inside `path` (or is the runtime home itself), so `path` is split.
    fn below(&self, path: &Path) -> bool {
        self.home.starts_with(path) || self.closed.iter().any(|store| store.starts_with(path))
    }
}

/// Grants each entry of `folder`, a folder that holds a target.
fn split(folder: &Path, targets: &Targets, rules: &mut Vec<(PathBuf, Grant)>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        // A symlink needs no rule: Landlock checks the path it resolves to.
        if entry.file_type().is_ok_and(|kind| kind.is_symlink()) {
            continue;
        }
        let path = entry.path();
        match targets.grant(&path) {
            Some(Some(grant)) => rules.push((path, grant)),
            Some(None) => {}
            None if targets.below(&path) => split(&path, targets, rules),
            None => rules.push((path, Grant::Full)),
        }
    }
}

/// The Landlock ABI of the running kernel (0 when Landlock is missing or disabled).
pub fn kernel_abi() -> i64 {
    // SAFETY: LANDLOCK_CREATE_RULESET_VERSION takes no attributes and returns the ABI or -1.
    let abi = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<libc::c_void>(),
            0usize,
            1u32, // LANDLOCK_CREATE_RULESET_VERSION
        )
    };
    abi.max(0)
}

/// Whether bot shells can start inside the guard here: Landlock with ABI 2 or later is enabled
/// and nothing (seccomp, a container profile) blocks it. Probed once.
pub fn available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        let applies = ruleset_for(&[(PathBuf::from("/"), Grant::Full)])
            .map(|ruleset| {
                let mut probe = std::process::Command::new("/bin/sh");
                probe
                    .args(["-c", "true"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                // SAFETY: `restrict_self` makes only async-signal-safe system calls.
                unsafe {
                    probe.pre_exec(move || restrict_self(&ruleset));
                }
                probe.status().is_ok_and(|status| status.success())
            })
            .unwrap_or(false);
        let abi = kernel_abi();
        // SAFETY: `geteuid` has no preconditions and always succeeds.
        if unsafe { libc::geteuid() } == 0 {
            tracing::warn!(
                "RushDino runs as root, so bots' commands run as root too; run it as an ordinary \
                 user (the server image does)"
            );
        }
        if !applies {
            tracing::warn!(
                landlock_abi = abi,
                "Landlock (ABI 2 or later) cannot be applied here; bot shells run without the OS guard"
            );
        } else if abi < 3 {
            tracing::warn!(
                landlock_abi = abi,
                "Landlock before ABI 3 cannot stop truncate(2) on the runtime home's private files"
            );
        } else {
            tracing::info!(landlock_abi = abi, "bot shells run under the Landlock guard");
        }
        applies
    })
}

/// The Landlock ruleset for a bot's shell under `runtime_home`, with the operator's home
/// `user_home` (see [`plan`]), ready for [`restrict_self`].
pub fn ruleset(runtime_home: &Path, user_home: Option<&Path>) -> Result<OwnedFd, String> {
    ruleset_for(&plan(runtime_home, user_home)?)
}

/// A shell that may write only beneath the given directories, subject to the normal runtime and
/// credential protections. Roots must already exist; an invalid root fails closed. ABI 3 is
/// required because earlier Landlock versions cannot restrict truncating an existing file.
pub fn fenced_ruleset(
    runtime_home: &Path,
    user_home: Option<&Path>,
    writable: &[PathBuf],
) -> Result<OwnedFd, String> {
    if kernel_abi() < 3 {
        return Err("Landlock ABI 3 or later is required for write confinement".to_owned());
    }
    fenced_ruleset_for(&fenced_plan(runtime_home, user_home, writable)?)
}

fn fenced_plan(
    runtime_home: &Path,
    user_home: Option<&Path>,
    writable: &[PathBuf],
) -> Result<Vec<(PathBuf, Grant)>, String> {
    let roots: Vec<PathBuf> = writable
        .iter()
        .map(|root| {
            let resolved = root
                .canonicalize()
                .map_err(|error| format!("{}: {error}", root.display()))?;
            if resolved != *root || resolved.parent().is_none() || !resolved.is_dir() {
                return Err(format!(
                    "{} must be a canonical non-root directory",
                    root.display()
                ));
            }
            Ok(resolved)
        })
        .collect::<Result<_, String>>()?;
    let mut fenced = Vec::new();
    let mut allow_null = false;
    let null = Path::new("/dev/null");
    for (path, grant) in plan(runtime_home, user_home)? {
        if grant == Grant::Full && null.starts_with(&path) {
            allow_null = true;
        }
        // A read rule may cover an entire subtree: Landlock adds access across matching rules.
        fenced.push((path.clone(), Grant::ReadOnly));
        if grant == Grant::Full {
            for root in &roots {
                // Intersect the original grant with each root. Never grant an ancestor of a
                // private or read-only path, even if a writable root contains that path.
                if root.starts_with(&path) {
                    fenced.push((root.clone(), Grant::Full));
                } else if path.starts_with(root) {
                    fenced.push((path.clone(), Grant::Full));
                }
            }
        }
    }
    // Shell redirection to the null device is not a workspace write. Grant this single
    // device only when the original policy allowed it; never grant the rest of /dev.
    if allow_null
        && null.canonicalize().is_ok_and(|resolved| resolved == null)
        && std::fs::symlink_metadata(null)
            .is_ok_and(|metadata| metadata.file_type().is_char_device())
    {
        fenced.push((null.to_owned(), Grant::Full));
    }
    Ok(fenced)
}

fn handled() -> Result<RulesetCreated, String> {
    Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::from_all(ABI_REQUIRED))
        .and_then(|ruleset| {
            ruleset
                .set_compatibility(CompatLevel::BestEffort)
                .handle_access(AccessFs::from_all(ABI_TARGET))
        })
        .and_then(|ruleset| ruleset.create())
        .map_err(|error| format!("Landlock: {error}"))
}

fn ruleset_for(rules: &[(PathBuf, Grant)]) -> Result<OwnedFd, String> {
    let mut ruleset = handled()?;
    let all = AccessFs::from_all(ABI_TARGET);
    // Listing is granted everywhere: the split folders hold entries the command must find.
    add(&mut ruleset, Path::new("/"), AccessFs::ReadDir.into());
    for (path, grant) in rules {
        let access = match grant {
            Grant::Full => all,
            Grant::ReadOnly => AccessFs::from_read(ABI_TARGET),
        };
        add(&mut ruleset, path, access);
    }
    Option::<OwnedFd>::from(ruleset).ok_or_else(|| "Landlock is not enforced".to_owned())
}

// Pin each write grant before checking its actual path. If a directory was swapped for a
// symlink after planning, it must not turn a workspace grant into access somewhere else.
fn fenced_ruleset_for(rules: &[(PathBuf, Grant)]) -> Result<OwnedFd, String> {
    let mut ruleset = handled()?;
    add(&mut ruleset, Path::new("/"), AccessFs::ReadDir.into());
    for (path, grant) in rules {
        if *grant == Grant::ReadOnly {
            add(&mut ruleset, path, AccessFs::from_read(ABI_TARGET));
            continue;
        }
        let Ok(name) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
            continue;
        };
        // SAFETY: name is NUL-terminated and these flags take no mode argument.
        let fd = unsafe { libc::open(name.as_ptr(), libc::O_PATH | libc::O_CLOEXEC) };
        if fd < 0 {
            continue;
        }
        // SAFETY: fd was just returned by open and is uniquely owned.
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        let actual = std::fs::read_link(format!("/proc/self/fd/{}", fd.as_raw_fd()));
        if !actual.is_ok_and(|actual| actual == *path) {
            continue;
        }
        let Ok(metadata) = std::fs::metadata(format!("/proc/self/fd/{}", fd.as_raw_fd())) else {
            continue;
        };
        let access = if metadata.is_dir() {
            AccessFs::from_all(ABI_TARGET)
        } else {
            AccessFs::from_all(ABI_TARGET) & AccessFs::from_file(ABI_TARGET)
        };
        if let Err(error) = (&mut ruleset).add_rule(PathBeneath::new(fd, access)) {
            tracing::debug!(%error, path = %path.display(), "shell guard skipped a path");
        }
    }
    Option::<OwnedFd>::from(ruleset).ok_or_else(|| "Landlock is not enforced".to_owned())
}

/// One rule; a path that is gone or cannot be opened is skipped, which grants less.
fn add(ruleset: &mut RulesetCreated, path: &Path, access: BitFlags<AccessFs>) {
    let Ok(metadata) = std::fs::metadata(path) else {
        return;
    };
    let access = if metadata.is_dir() {
        access
    } else {
        access & AccessFs::from_file(ABI_TARGET)
    };
    if access.is_empty() {
        return;
    }
    let Ok(fd) = PathFd::new(path) else {
        return;
    };
    if let Err(error) = ruleset.add_rule(PathBeneath::new(fd, access)) {
        tracing::debug!(%error, path = %path.display(), "shell guard skipped a path");
    }
}

/// Enters the domain `ruleset` describes. Runs in the forked child, so it only makes system
/// calls and never allocates.
pub fn restrict_self(ruleset: &OwnedFd) -> io::Result<()> {
    let one: libc::c_ulong = 1;
    let zero: libc::c_ulong = 0;
    // SAFETY: plain system calls; `ruleset` stays open for the caller's life.
    unsafe {
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, one, zero, zero, zero) != 0 {
            return Err(io::Error::last_os_error());
        }
        if libc::syscall(libc::SYS_landlock_restrict_self, ruleset.as_raw_fd(), 0) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "landlock_guard_tests.rs"]
mod tests;
