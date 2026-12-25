//! The OS guard on the shells bots start, on Linux: the promise of the macOS profile in
//! [`crate::shell_guard`] built from Landlock rules. A command's [`Fence`] decides what it may
//! write; reading stays open everywhere except the runtime home's private state and the
//! operator's credential stores, and the configuration stays read-only.
//!
//! Landlock only grants, so a path that must get less than the folder around it (a private file
//! in the runtime home, a credential store, a CLI's settings inside its writable state folder)
//! is carved out by splitting: the folders above it get no rule of their own, each of their
//! entries gets one, except the carved-out path. What follows from that:
//! - an entry created later right inside a split folder has no rights for the command that runs
//!   then: bots cannot add files at the top of the runtime home or of the folders above it, and
//!   nothing can move or replace the runtime home;
//! - folder names can still be listed everywhere (listing is granted beneath `/`), so a bot sees
//!   the names inside `updates/` but cannot open them;
//! - before Linux 6.2 (Landlock ABI 2) the guard cannot stop `truncate(2)` on a private file;
//! - commands run with `no_new_privs`, so set-user-ID programs such as `sudo` do not elevate.
//!
//! Network: with Landlock ABI 4 and a fence that sends traffic through the egress proxy, TCP
//! connections are allowed only to unprivileged ports (1024 and up), where the proxy and local
//! servers listen; HTTP, HTTPS and SSH to other machines must go through the proxy. Landlock
//! filters by port only, so a server elsewhere listening on a high port stays reachable, and
//! UDP (DNS) is not filtered.
use std::{
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    os::unix::{ffi::OsStrExt, fs::FileTypeExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Stdio,
    sync::OnceLock,
};

use landlock::{
    Access, AccessFs, AccessNet, BitFlags, CompatLevel, Compatible, NetPort, PathBeneath, PathFd,
    Ruleset, RulesetAttr, RulesetCreated, RulesetCreatedAttr, ABI,
};

use crate::{
    fence::Fence,
    shell_guard::{RUNTIME_PRIVATE, SHELL_PRIVATE, SHELL_READ_ONLY},
};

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

/// The rules for a bot's shell under `runtime_home` held to `fence`, outermost first: each path
/// that gets a rule and what it gets. `user_home` is the operator's home, whose credential stores
/// ([`crate::shell_guard::credential_stores`]) get no rule and whose coding CLIs' settings stay
/// read-only. Paths are real (symlinks resolved), since Landlock checks real paths.
pub fn plan(
    runtime_home: &Path,
    user_home: Option<&Path>,
    fence: &Fence,
) -> Result<Vec<(PathBuf, Grant)>, String> {
    let home = runtime_home
        .canonicalize()
        .map_err(|error| format!("{}: {error}", runtime_home.display()))?;
    if home.parent().is_none() {
        return Err("the runtime home cannot be the root folder".to_owned());
    }
    // A store that does not exist holds nothing, and a bot cannot create it: the folder it
    // would go in is split, and new entries in a split folder get no rights.
    let mut closed: Vec<PathBuf> = user_home
        .map(crate::shell_guard::credential_stores)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|store| store.canonicalize().ok())
        .filter(|store| store.parent().is_some())
        .collect();
    // The runtime home's private entries, the database by any of its names (the WAL, shared
    // memory, journal and backups) included.
    let mut read_only = Vec::new();
    for entry in std::fs::read_dir(&home).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("data.db")
            || RUNTIME_PRIVATE
                .iter()
                .chain(&SHELL_PRIVATE)
                .any(|private| *private == name)
        {
            closed.push(entry.path());
        } else if SHELL_READ_ONLY.contains(&name.as_str()) {
            read_only.push(entry.path());
        }
    }
    if let Some(user_home) = user_home {
        read_only.extend(
            crate::fence::cli_config(user_home)
                .iter()
                .filter_map(|path| path.canonicalize().ok()),
        );
    }
    let mut writable: Vec<PathBuf> = fence
        .writable
        .iter()
        .filter_map(|root| root.canonicalize().ok())
        .collect();
    if !fence.writes_anywhere() {
        writable.push(PathBuf::from("/dev"));
    }
    let targets = Targets {
        home,
        closed,
        read_only,
        writable,
    };
    let mut rules = Vec::new();
    targets.visit(Path::new("/"), &mut rules);
    Ok(rules)
}

/// What a plan gives each path, by the most specific rule: closed paths nothing, read-only
/// exceptions reading, writable roots everything, the rest reading.
struct Targets {
    /// The runtime home, which no command may move or add entries to.
    home: PathBuf,
    /// Paths that get no rights: the runtime home's private state, credential stores.
    closed: Vec<PathBuf>,
    /// Paths that stay read-only even inside a writable root.
    read_only: Vec<PathBuf>,
    /// The fence's writable roots that exist.
    writable: Vec<PathBuf>,
}

impl Targets {
    fn want(&self, path: &Path) -> Option<Grant> {
        if self.closed.iter().any(|closed| path.starts_with(closed)) {
            return None;
        }
        if self
            .read_only
            .iter()
            .any(|exception| path.starts_with(exception))
        {
            return Some(Grant::ReadOnly);
        }
        if self.writable.iter().any(|root| path.starts_with(root)) {
            return Some(Grant::Full);
        }
        Some(Grant::ReadOnly)
    }

    /// Whether a path below `path` must get less than `grant`, so `path` gets no rule of its
    /// own and its entries are granted one by one. The runtime home and the folders above it
    /// are always split, so nothing can replace them.
    fn split_needed(&self, path: &Path, grant: Grant) -> bool {
        let below = |target: &PathBuf| target.starts_with(path) && target != path;
        self.home.starts_with(path)
            || self.closed.iter().any(below)
            || (grant == Grant::Full && self.read_only.iter().any(below))
    }

    fn visit(&self, path: &Path, rules: &mut Vec<(PathBuf, Grant)>) {
        let Some(grant) = self.want(path) else {
            return;
        };
        if self.split_needed(path, grant) {
            let Ok(entries) = std::fs::read_dir(path) else {
                return;
            };
            let mut entries: Vec<_> = entries.flatten().collect();
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                // A symlink needs no rule: Landlock checks the path it resolves to.
                if entry.file_type().is_ok_and(|kind| kind.is_symlink()) {
                    continue;
                }
                self.visit(&entry.path(), rules);
            }
            return;
        }
        rules.push((path.to_path_buf(), grant));
        if grant == Grant::ReadOnly {
            // Writable roots inside a read-only folder get their own, wider rule.
            let mut inner: Vec<&PathBuf> = self
                .writable
                .iter()
                .filter(|root| root.starts_with(path) && root.as_path() != path)
                .collect();
            inner.sort();
            let mut last: Option<&PathBuf> = None;
            for root in inner {
                if last.is_some_and(|outer| root.starts_with(outer)) {
                    continue;
                }
                if self.want(root) == Some(Grant::Full) {
                    self.visit(root, rules);
                }
                last = Some(root);
            }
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
        let applies = ruleset_for(&[(PathBuf::from("/"), Grant::Full)], false)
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
/// `user_home`, held to `fence` (see [`plan`]), ready for [`restrict_self`].
pub fn ruleset(
    runtime_home: &Path,
    user_home: Option<&Path>,
    fence: &Fence,
) -> Result<OwnedFd, String> {
    ruleset_for(
        &plan(runtime_home, user_home, fence)?,
        fence.proxied_network,
    )
}

/// A shell that may write only beneath the given directories, subject to the normal runtime and
/// credential protections. Roots must already exist; an invalid root fails closed. ABI 3 is
/// required because earlier Landlock versions cannot restrict truncating an existing file.
pub fn fenced_ruleset(
    runtime_home: &Path,
    user_home: Option<&Path>,
    writable: &[PathBuf],
    proxied_network: bool,
) -> Result<OwnedFd, String> {
    if kernel_abi() < 3 {
        return Err("Landlock ABI 3 or later is required for write confinement".to_owned());
    }
    fenced_ruleset_for(
        &fenced_plan(runtime_home, user_home, writable)?,
        proxied_network,
    )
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
    // Note: Landlock has no negative rules, so a writable Space root cannot deny writes to
    // `.git` (or newly created nested `.git` entries) without splitting `root` — which would
    // block creating new top-level files directly in `root`. Brokered `git_remote` and
    // `checkpoint` therefore enforce `.git` / `gitdir:` / `git-common-dir` containment and
    // local config checks on both macOS and Linux.
    let mut fenced = Vec::new();
    let mut allow_null = false;
    let null = Path::new("/dev/null");
    for (path, grant) in plan(runtime_home, user_home, &Fence::open())? {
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

/// The lowest TCP port a fenced command may connect to directly.
pub const FIRST_DIRECT_PORT: u16 = 1024;

fn handled(network: bool) -> Result<RulesetCreated, String> {
    let ruleset = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::from_all(ABI_REQUIRED))
        .and_then(|ruleset| {
            ruleset
                .set_compatibility(CompatLevel::BestEffort)
                .handle_access(AccessFs::from_all(ABI_TARGET))
        });
    let ruleset = if network {
        // Best effort: a kernel before ABI 4 keeps TCP open, as the module notes say.
        ruleset.and_then(|ruleset| ruleset.handle_access(AccessNet::ConnectTcp))
    } else {
        ruleset
    };
    ruleset
        .and_then(|ruleset| ruleset.create())
        .map_err(|error| format!("Landlock: {error}"))
}

fn ruleset_for(rules: &[(PathBuf, Grant)], network: bool) -> Result<OwnedFd, String> {
    let mut ruleset = handled(network)?;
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
    add_network_rules(&mut ruleset, network)?;
    Option::<OwnedFd>::from(ruleset).ok_or_else(|| "Landlock is not enforced".to_owned())
}

fn add_network_rules(ruleset: &mut RulesetCreated, network: bool) -> Result<(), String> {
    if network && kernel_abi() >= 4 {
        for port in FIRST_DIRECT_PORT..=u16::MAX {
            RulesetCreatedAttr::add_rule(&mut *ruleset, NetPort::new(port, AccessNet::ConnectTcp))
                .map_err(|error| format!("Landlock: {error}"))?;
        }
    }
    Ok(())
}

// Pin each write grant before checking its actual path. If a directory was swapped for a
// symlink after planning, it must not turn a workspace grant into access somewhere else.
fn fenced_ruleset_for(rules: &[(PathBuf, Grant)], network: bool) -> Result<OwnedFd, String> {
    let mut ruleset = handled(network)?;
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
    add_network_rules(&mut ruleset, network)?;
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
