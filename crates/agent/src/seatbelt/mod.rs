//! Shell commands under a Seatbelt profile: a `Confinement` confines file writes to a few
//! roots and denies the network; a `Fence` keeps reads and the network open and confines writes.
//! On Linux a `Fence` is applied with Landlock instead (ADR 0018).
use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};

use rushdino_security::confinement::SANDBOX_EXEC;

mod profile;
mod runner;

pub(crate) use runner::shell_path;
#[cfg(test)]
use runner::tool_dirs;
pub use runner::{fenced_command, run, run_fenced, run_shell, run_unconfined};

#[derive(Debug, Clone)]
pub struct Confinement {
    /// Canonical roots where writes are allowed.
    pub writable: Vec<PathBuf>,
    /// Canonical roots that cannot be read, unless inside `writable`.
    pub unreadable: Vec<PathBuf>,
}

/// Whether `sandbox-exec` exists and can apply a profile from this process; a process that is
/// already inside a sandbox cannot.
pub fn available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        if !cfg!(target_os = "macos") || !Path::new(SANDBOX_EXEC).exists() {
            return false;
        }
        let applies = std::process::Command::new(SANDBOX_EXEC)
            .args(["-p", "(version 1)(allow default)", "/usr/bin/true"])
            .output()
            .is_ok_and(|output| output.status.success());
        if !applies {
            tracing::warn!(
                "sandbox-exec cannot apply a profile here; shell commands run unconfined"
            );
        }
        applies
    })
}

/// The OS mechanism that fences shell commands (ADR 0018).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FenceKind {
    Seatbelt,
    Landlock,
}

impl FenceKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Seatbelt => "seatbelt",
            Self::Landlock => "landlock",
        }
    }
}

/// The fence agent shell commands run in on this host; none where neither Seatbelt nor Landlock
/// can be applied, and then every command asks first (ADR 0017, 0018).
pub fn shell_fence() -> Option<FenceKind> {
    if available() {
        return Some(FenceKind::Seatbelt);
    }
    #[cfg(target_os = "linux")]
    if crate::landlock_fence::available() {
        return Some(FenceKind::Landlock);
    }
    None
}

/// What health and Settings show for `shell_fence`.
pub fn shell_fence_label() -> &'static str {
    shell_fence().map_or("unavailable", FenceKind::label)
}

/// Where a shell may write; it may read everything and use the network.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Fence {
    /// Canonical roots where writes are allowed.
    pub writable: Vec<PathBuf>,
    /// Files and trees of the runtime home the shell can neither read nor write.
    pub protected: Vec<PathBuf>,
}

/// Package-manager and build caches under the user's home that stay writable.
const HOME_CACHES: [&str; 11] = [
    ".cargo/registry",
    ".cargo/git",
    ".cargo/.package-cache",
    ".npm",
    ".bun/install/cache",
    "Library/pnpm",
    ".yarn/berry",
    ".cache",
    "Library/Caches",
    ".swiftpm",
    "Library/org.swift.swiftpm",
];

/// Parts of the runtime home that hold secrets and state.
const RUNTIME_STATE: [&str; 10] = [
    "config.lock",
    "config.toml",
    "config.tmp",
    "credentials.toml",
    "data.db",
    "data.db-wal",
    "data.db-shm",
    "data.db-journal",
    ".locks",
    "updates",
];

/// The temp directories every shell may write, canonicalized; together they are one write scope.
pub fn temp_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for root in [std::env::temp_dir(), "/tmp".into(), "/var/tmp".into()] {
        if let Ok(root) = root.canonicalize() {
            roots.push(root);
        }
    }
    #[cfg(target_os = "linux")]
    if let Ok(shm) = Path::new("/dev/shm").canonicalize() {
        roots.push(shm);
    }
    roots
}

/// Whether the effective writable paths overlap any shared temporary root.
pub fn writes_temp(paths: &[PathBuf]) -> bool {
    let roots = temp_roots();
    paths.iter().any(|path| {
        let path = path.canonicalize().unwrap_or_else(|_| path.clone());
        roots
            .iter()
            .any(|root| path.starts_with(root) || root.starts_with(&path))
    })
}

impl Fence {
    /// Writes allowed in `workspace`, the temp directories and the home caches; the
    /// runtime state under `runtime_home` is closed.
    pub fn for_workspace(workspace: &Path, runtime_home: &Path) -> Self {
        let mut writable = vec![workspace.to_path_buf()];
        writable.extend(temp_roots());
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            writable.extend(HOME_CACHES.iter().map(|cache| home.join(cache)));
        }
        writable.sort();
        writable.dedup();
        let runtime_home = runtime_home
            .canonicalize()
            .unwrap_or_else(|_| runtime_home.to_path_buf());
        let protected = RUNTIME_STATE
            .iter()
            .flat_map(|name| {
                let path = runtime_home.join(name);
                [Some(path.clone()), path.canonicalize().ok()]
            })
            .flatten()
            .collect();
        Self {
            writable,
            protected,
        }
    }
}

pub struct Output {
    pub status: String,
    pub stdout: String,
    pub stderr: String,
}

#[cfg(test)]
#[path = "seatbelt_tests.rs"]
mod tests;
