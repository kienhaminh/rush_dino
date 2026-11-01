//! The shell fence on Linux (ADR 0018): the shell enters a Landlock domain before it executes.
//!
//! Landlock only grants, so "everything but the closed paths" is granted piecewise: a folder that
//! holds a closed path gets no rule of its own; each of its entries gets one, except the closed
//! paths and the folders on the way to them, which are split the same way. Entries are listed
//! when the command starts, so one created later in a split folder stays closed to that command.
use std::{
    io,
    os::fd::{AsRawFd, OwnedFd},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::Stdio,
    sync::OnceLock,
};

use landlock::{
    Access, AccessFs, BitFlags, CompatLevel, Compatible, PathBeneath, PathFd, Ruleset, RulesetAttr,
    RulesetCreated, RulesetCreatedAttr, ABI,
};

use crate::seatbelt::Fence;

/// Truncation joined Landlock in ABI 3; below it a closed file could still be truncated, so the
/// fence counts as unavailable there rather than applying in part.
const ABI_NEEDED: ABI = ABI::V3;

/// Device files a shell writes to whatever its fence.
const DEVICES: [&str; 6] = [
    "/dev/null",
    "/dev/zero",
    "/dev/full",
    "/dev/tty",
    "/dev/ptmx",
    "/dev/pts",
];

/// Whether this process can start a command inside the fence: Landlock with ABI 3 or later is
/// enabled and nothing (seccomp, a container profile) blocks it.
pub fn available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        let probe = Fence {
            writable: Vec::new(),
            protected: Vec::new(),
        };
        let applies = command(Path::new("/bin/sh"), &probe)
            .args(["-c", "true"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if !applies {
            tracing::warn!(
                "Landlock (ABI 3 or later) cannot be applied here; shell commands run unconfined"
            );
        }
        applies
    })
}

/// `program` set up to enter the fence before it executes; add its arguments. A fence that cannot
/// be built yields a command that fails to start.
pub fn command(program: &Path, fence: &Fence) -> std::process::Command {
    let ruleset = ruleset(fence)
        .map_err(|error| {
            tracing::warn!(%error, "shell fence cannot be built; the command is denied");
        })
        .ok();
    let mut command = std::process::Command::new(program);
    // SAFETY: runs between fork and exec and makes only async-signal-safe system calls.
    unsafe {
        command.pre_exec(move || restrict(ruleset.as_ref()));
    }
    command
}

/// Enters the domain `ruleset` describes. No allocation: it runs in the forked child.
fn restrict(ruleset: Option<&OwnedFd>) -> io::Result<()> {
    let Some(ruleset) = ruleset else {
        return Err(io::Error::from_raw_os_error(libc::EPERM));
    };
    let one: libc::c_ulong = 1;
    let zero: libc::c_ulong = 0;
    // SAFETY: plain system calls; `ruleset` stays open for the closure's life.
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

/// The ruleset of `fence`: listing everywhere, reading and executing everywhere but the closed
/// paths, writing in the writable roots but the closed paths, and the shell's device files.
fn ruleset(fence: &Fence) -> Result<OwnedFd, String> {
    let read = AccessFs::from_read(ABI_NEEDED);
    let all = AccessFs::from_all(ABI_NEEDED);
    let created = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(all)
        .and_then(|ruleset| ruleset.create())
        .map_err(|error| format!("Landlock: {error}"))?;
    // A closed path stays closed while missing (a planted `data.db-wal` would be replayed), but
    // one whose folder is missing (no runtime home there) closes nothing.
    let closed: Vec<PathBuf> = fence
        .protected
        .iter()
        .filter(|path| path.parent().is_some_and(Path::exists))
        .flat_map(|path| [Some(path.clone()), path.canonicalize().ok()])
        .flatten()
        .collect();
    let mut rules = Rules {
        ruleset: created,
        closed,
    };
    rules.add(Path::new("/"), AccessFs::ReadDir.into());
    rules.grant(Path::new("/"), read);
    for root in &fence.writable {
        if let Ok(root) = root.canonicalize() {
            rules.grant(&root, all);
        }
    }
    for device in DEVICES {
        rules.add(Path::new(device), AccessFs::ReadFile | AccessFs::WriteFile);
    }
    Option::<OwnedFd>::from(rules.ruleset).ok_or_else(|| "Landlock is not enforced".to_owned())
}

struct Rules {
    ruleset: RulesetCreated,
    /// Paths no rule may cover.
    closed: Vec<PathBuf>,
}

impl Rules {
    /// Grants `access` beneath `path` minus the closed paths.
    fn grant(&mut self, path: &Path, access: BitFlags<AccessFs>) {
        if self.closed.iter().any(|closed| path.starts_with(closed)) {
            return;
        }
        if !self.closed.iter().any(|closed| closed.starts_with(path)) {
            self.add(path, access);
            return;
        }
        let Ok(entries) = std::fs::read_dir(path) else {
            return;
        };
        for entry in entries.flatten() {
            // A symlink needs no rule: Landlock checks the path it resolves to.
            if entry.file_type().is_ok_and(|kind| kind.is_symlink()) {
                continue;
            }
            self.grant(&entry.path(), access);
        }
    }

    /// One rule; a path that is gone or cannot be opened is skipped, which grants less.
    fn add(&mut self, path: &Path, access: BitFlags<AccessFs>) {
        let Ok(metadata) = std::fs::metadata(path) else {
            return;
        };
        let access = if metadata.is_dir() {
            access
        } else {
            access & AccessFs::from_file(ABI_NEEDED)
        };
        if access.is_empty() {
            return;
        }
        let Ok(fd) = PathFd::new(path) else {
            return;
        };
        if let Err(error) = (&mut self.ruleset).add_rule(PathBeneath::new(fd, access)) {
            tracing::debug!(%error, path = %path.display(), "shell fence skipped a path");
        }
    }
}

#[cfg(test)]
#[path = "landlock_fence_tests.rs"]
mod tests;
