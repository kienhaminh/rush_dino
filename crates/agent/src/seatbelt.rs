//! Shell commands under a Seatbelt profile: a `Confinement` confines file writes to a few
//! roots and denies the network; a `Fence` keeps reads and the network open and confines writes.
//! On Linux a `Fence` is applied with Landlock instead (ADR 0018).
use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

use tokio::io::AsyncReadExt;
use tokio::process::Command;

use rushdino_common::{AppError, Result};
use rushdino_security::confinement::{sandbox_command, sbpl_string, SANDBOX_EXEC};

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
const RUNTIME_STATE: [&str; 9] = [
    "config.lock",
    "config.toml",
    "config.tmp",
    "credentials.toml",
    "data.db",
    "data.db-wal",
    "data.db-shm",
    "data.db-journal",
    ".locks",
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

/// `program` set up to run inside `fence` (Landlock on Linux, `sandbox-exec` elsewhere), without
/// the operator's secret in its environment; add its arguments. A fence that cannot be expressed
/// denies the command.
pub fn fenced_command(program: &Path, fence: &Fence) -> tokio::process::Command {
    if let Err(error) = validate_protected_links(fence) {
        tracing::warn!(%error, "shell fence cannot be applied; the command is denied");
        return tokio::process::Command::new("/");
    }
    #[cfg(target_os = "linux")]
    let mut command: tokio::process::Command =
        crate::landlock_fence::command(program, fence).into();
    #[cfg(not(target_os = "linux"))]
    let mut command: tokio::process::Command = {
        let profile = fence_profile(fence).unwrap_or_else(|error| {
            tracing::warn!(%error, "shell fence cannot be expressed; the command is denied");
            "(version 1)\n(deny default)\n".to_owned()
        });
        sandbox_command(&profile, program).into()
    };
    command.env_remove(rushdino_common::config::API_SECRET_ENV);
    command
}

#[cfg(unix)]
fn validate_protected_links(fence: &Fence) -> std::result::Result<(), String> {
    use std::os::unix::fs::MetadataExt;

    for path in &fence.protected {
        if !matches!(
            path.file_name().and_then(|name| name.to_str()),
            Some("config.toml" | "config.tmp" | "config.lock" | "credentials.toml")
        ) {
            continue;
        }
        match std::fs::metadata(path) {
            Ok(metadata) if metadata.is_file() && metadata.nlink() == 1 => {}
            Ok(_) => {
                return Err(format!(
                    "protected file has an unsafe type or links: {}",
                    path.display()
                ))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                match std::fs::symlink_metadata(path) {
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    _ => {
                        return Err(format!(
                            "protected file cannot be inspected: {}",
                            path.display()
                        ))
                    }
                }
            }
            Err(_) => {
                return Err(format!(
                    "protected file cannot be inspected: {}",
                    path.display()
                ))
            }
        }
    }
    Ok(())
}

#[cfg(not(unix))]
fn validate_protected_links(_fence: &Fence) -> std::result::Result<(), String> {
    Err("protected file links cannot be checked on this platform".to_owned())
}

#[cfg_attr(target_os = "linux", allow(dead_code))]
fn fence_profile(fence: &Fence) -> std::result::Result<String, String> {
    let writable = subpaths(&fence.writable)?;
    let mut rules = vec![
        "(version 1)".to_owned(),
        "(allow default)".to_owned(),
        "(deny file-write* (subpath \"/\"))".to_owned(),
        format!("(allow file-write* {writable})"),
        "(allow file-write* (literal \"/dev/null\") (literal \"/dev/zero\") (literal \"/dev/tty\") (literal \"/dev/dtracehelper\"))".to_owned(),
        "(allow file-write-data (regex #\"^/dev/(tty|pty|ttys)[a-z0-9]*$\"))".to_owned(),
    ];
    if !fence.protected.is_empty() {
        let protected = subpaths(&fence.protected)?;
        rules.push(format!("(deny file-read* file-write* {protected})"));
    }
    let mut ancestors = Vec::new();
    for protected in &fence.protected {
        let Some(parent) = protected.parent() else {
            continue;
        };
        for root in &fence.writable {
            let root = root.canonicalize().unwrap_or_else(|_| root.clone());
            if !parent.starts_with(&root) {
                continue;
            }
            for ancestor in parent
                .ancestors()
                .take_while(|path| path.starts_with(&root))
            {
                ancestors.push(ancestor.to_path_buf());
            }
        }
    }
    ancestors.sort();
    ancestors.dedup();
    if !ancestors.is_empty() {
        let literals = ancestors
            .iter()
            .map(|path| {
                let text = path
                    .to_str()
                    .ok_or_else(|| format!("{} is not UTF-8", path.display()))?;
                Ok(format!("(literal {})", sbpl_string(text)?))
            })
            .collect::<std::result::Result<Vec<_>, String>>()?
            .join(" ");
        rules.push(format!("(deny file-write-unlink {literals})"));
    }
    Ok(rules.join("\n") + "\n")
}

/// Toolchain folders a login shell usually adds to `PATH` but a server started by launchd does not
/// inherit. None is writable inside the fence.
const SYSTEM_TOOL_DIRS: [&str; 2] = ["/opt/homebrew/bin", "/usr/local/bin"];
const HOME_TOOL_DIRS: [&str; 5] = [
    ".local/bin",
    ".bun/bin",
    ".cargo/bin",
    ".volta/bin",
    ".npm-global/bin",
];

/// `PATH` for an agent shell. The CLI next to the running server (or, under
/// `cargo test`, next to the `deps` directory) is first, so a plain `rushdino`
/// command resolves without an absolute path. Existing toolchain folders the server's own `PATH`
/// lacks come last, so a project's checks find `bun`, `cargo` or `node` without a `PATH` export.
pub(crate) fn shell_path() -> OsString {
    let mut dirs: Vec<PathBuf> =
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect();
    if let Some(dir) = cli_directory() {
        if dirs.first() != Some(&dir) {
            dirs.insert(0, dir);
        }
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    for dir in tool_dirs(home.as_deref()) {
        if dir.is_dir() && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    std::env::join_paths(&dirs).unwrap_or_else(|_| std::env::var_os("PATH").unwrap_or_default())
}

/// The toolchain folders to look for, newest Node from nvm last.
fn tool_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = SYSTEM_TOOL_DIRS.iter().map(PathBuf::from).collect();
    if let Some(home) = home {
        dirs.extend(HOME_TOOL_DIRS.iter().map(|dir| home.join(dir)));
        let mut nodes: Vec<PathBuf> = std::fs::read_dir(home.join(".nvm/versions/node"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path().join("bin"))
            .collect();
        nodes.sort();
        dirs.extend(nodes.pop());
    }
    dirs
}

fn cli_directory() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let mut candidates = vec![dir.to_path_buf()];
    if dir.file_name().is_some_and(|name| name == "deps") {
        if let Some(parent) = dir.parent() {
            candidates.push(parent.to_path_buf());
        }
    }
    candidates
        .into_iter()
        .find(|dir| dir.join("rushdino").is_file())
}

fn subpaths(roots: &[PathBuf]) -> std::result::Result<String, String> {
    roots
        .iter()
        .map(|root| {
            let text = root
                .to_str()
                .ok_or_else(|| format!("{} is not UTF-8", root.display()))?;
            Ok(format!("(subpath {})", sbpl_string(text)?))
        })
        .collect::<std::result::Result<Vec<_>, String>>()
        .map(|subpaths| subpaths.join(" "))
}

fn profile(confinement: &Confinement) -> std::result::Result<String, String> {
    let mut rules = vec![
        "(version 1)".to_owned(),
        "(deny default)".to_owned(),
        "(allow process-fork)".to_owned(),
        "(allow process-exec*)".to_owned(),
        "(allow signal (target same-sandbox))".to_owned(),
        "(allow sysctl-read)".to_owned(),
        "(allow file-read*)".to_owned(),
    ];
    if !confinement.unreadable.is_empty() {
        rules.push(format!(
            "(deny file-read* {})",
            subpaths(&confinement.unreadable)?
        ));
    }
    let writable = subpaths(&confinement.writable)?;
    rules.push(format!("(allow file-read* {writable})"));
    rules.push(format!("(allow file-write* {writable})"));
    rules.push(
        "(allow file-write-data file-ioctl (literal \"/dev/null\") (literal \"/dev/zero\"))"
            .to_owned(),
    );
    Ok(rules.join("\n") + "\n")
}

pub struct Output {
    pub status: String,
    pub stdout: String,
    pub stderr: String,
}

/// Runs `sh -c command` confined, in its own process group; the group is
/// killed once `sh` exits or times out.
pub async fn run(
    command: &str,
    cwd: &Path,
    confinement: &Confinement,
    env: &[(&str, &Path)],
    timeout: Duration,
) -> Result<Output> {
    let env: Vec<(&str, &OsStr)> = env.iter().map(|(k, v)| (*k, v.as_os_str())).collect();
    run_profile(profile(confinement), command, cwd, &env, timeout).await
}

/// Runs an agent shell, serializing shared temp writes across detached workers as well.
pub async fn run_shell(
    command: &str,
    cwd: &Path,
    runtime_home: &Path,
    fence: Option<&Fence>,
    env: &[(&str, &OsStr)],
    timeout: Duration,
) -> Result<Output> {
    let started = std::time::Instant::now();
    let writes_temp = fence.is_none_or(|fence| writes_temp(&fence.writable));
    // The execution owner keeps the descriptor, not the server waiting for a durable shell.
    let _temp_scope = if writes_temp {
        let directory = runtime_home.join(".locks");
        std::fs::create_dir_all(&directory)?;
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(directory.join("temp-write.lock"))?;
        loop {
            if started.elapsed() >= timeout {
                return Ok(Output {
                    status: "timed out".into(),
                    stdout: String::new(),
                    stderr: String::new(),
                });
            }
            match file.try_lock() {
                Ok(()) => break,
                Err(std::fs::TryLockError::WouldBlock) => {
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
                Err(std::fs::TryLockError::Error(error)) => return Err(error.into()),
            }
        }
        Some(file)
    } else {
        None
    };
    let timeout = timeout.saturating_sub(started.elapsed());
    match fence {
        Some(fence) => run_fenced(command, cwd, fence, env, timeout).await,
        None => run_unconfined(command, cwd, env, timeout).await,
    }
}

/// Like `run`, with writes confined to `fence`.
pub async fn run_fenced(
    command: &str,
    cwd: &Path,
    fence: &Fence,
    env: &[(&str, &OsStr)],
    timeout: Duration,
) -> Result<Output> {
    validate_protected_links(fence)
        .map_err(|error| AppError::Agent(format!("shell confinement failed: {error}")))?;
    #[cfg(not(target_os = "linux"))]
    if let Err(error) = fence_profile(fence) {
        return Err(AppError::Agent(format!(
            "shell confinement failed: {error}"
        )));
    }
    let mut child = fenced_command(Path::new("/bin/sh"), fence);
    child
        .args(["-c", command])
        .current_dir(cwd)
        .envs(env.iter().copied())
        .env("PATH", shell_path());
    run_process_group(child, timeout, "fenced shell failed").await
}

/// Runs a shell command without a Seatbelt profile, while still ensuring that
/// cancellation or timeout kills the process group on Unix.
pub async fn run_unconfined(
    command: &str,
    cwd: &Path,
    env: &[(&str, &OsStr)],
    timeout: Duration,
) -> Result<Output> {
    let mut child = Command::new("sh");
    child
        .args(["-c", command])
        .current_dir(cwd)
        .env_remove(rushdino_common::config::API_SECRET_ENV)
        .envs(env.iter().copied())
        .env("PATH", shell_path());
    run_process_group(child, timeout, "shell_exec failed").await
}

async fn run_profile(
    profile: std::result::Result<String, String>,
    command: &str,
    cwd: &Path,
    env: &[(&str, &OsStr)],
    timeout: Duration,
) -> Result<Output> {
    let profile =
        profile.map_err(|error| AppError::Agent(format!("shell confinement failed: {error}")))?;
    let mut child = Command::from(sandbox_command(&profile, Path::new("/bin/sh")));
    child
        .args(["-c", command])
        .current_dir(cwd)
        .envs(env.iter().copied());
    run_process_group(child, timeout, "sandbox-exec failed").await
}

async fn run_process_group(
    mut command: Command,
    timeout: Duration,
    spawn_error: &str,
) -> Result<Output> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command
        .spawn()
        .map_err(|error| AppError::Agent(format!("{spawn_error}: {error}")))?;
    #[cfg(unix)]
    let process_group = ProcessGroup(child.id());
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let status = tokio::time::timeout(timeout, child.wait()).await;
    #[cfg(unix)]
    drop(process_group);
    let status = match status {
        Ok(status) => status?.to_string(),
        Err(_) => {
            if let Err(error) = child.kill().await {
                tracing::warn!(%error, "confined shell kill failed");
            }
            "timed out".to_owned()
        }
    };
    Ok(Output {
        status,
        stdout: stdout.finish().await,
        stderr: stderr.finish().await,
    })
}

/// Kills the shell and descendants, including when the awaiting future is
/// dropped. `kill_on_drop` on the child remains the fallback on non-Unix hosts.
#[cfg(unix)]
struct ProcessGroup(Option<u32>);

#[cfg(unix)]
impl Drop for ProcessGroup {
    fn drop(&mut self) {
        if let Some(pgid) = self.0.and_then(|id| libc::pid_t::try_from(id).ok()) {
            // SAFETY: process_group(0) made the spawned command the leader of this group.
            unsafe {
                libc::killpg(pgid, libc::SIGKILL);
            }
        }
    }
}

struct Drain {
    buffer: Arc<Mutex<Vec<u8>>>,
    task: tokio::task::JoinHandle<()>,
}

fn drain<R: tokio::io::AsyncRead + Unpin + Send + 'static>(reader: Option<R>) -> Drain {
    let buffer = Arc::new(Mutex::new(Vec::new()));
    let sink = buffer.clone();
    let task = tokio::spawn(async move {
        let Some(mut reader) = reader else { return };
        let mut chunk = [0u8; 8192];
        while let Ok(read) = reader.read(&mut chunk).await {
            if read == 0 {
                break;
            }
            sink.lock()
                .unwrap_or_else(|e| e.into_inner())
                .extend_from_slice(&chunk[..read]);
        }
    });
    Drain { buffer, task }
}

impl Drain {
    /// What was read within two seconds of the command ending.
    async fn finish(self) -> String {
        let mut task = self.task;
        if tokio::time::timeout(Duration::from_secs(2), &mut task)
            .await
            .is_err()
        {
            task.abort();
        }
        let bytes = self.buffer.lock().unwrap_or_else(|e| e.into_inner());
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

#[cfg(test)]
#[path = "seatbelt_tests.rs"]
mod tests;
