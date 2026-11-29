use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};

use tokio::io::AsyncReadExt;
use tokio::process::Command;

use rushdino_common::{AppError, Result};
use rushdino_security::confinement::sandbox_command;

#[cfg(not(target_os = "linux"))]
use super::profile::fence_profile;
use super::{
    profile::{profile, validate_protected_links},
    writes_temp, Confinement, Fence, Output,
};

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
pub(super) fn tool_dirs(home: Option<&Path>) -> Vec<PathBuf> {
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
