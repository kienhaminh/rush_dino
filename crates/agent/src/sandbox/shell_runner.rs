//! Managed agent shell execution, toolchain `PATH` augmentation, temp roots, and
//! process-group cleanup.

use std::{
    collections::VecDeque,
    ffi::OsString,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};

use tokio::io::AsyncReadExt;
use tokio::process::Command;

use rushdino_common::{AppError, Result};

/// Toolchain folders a login shell usually adds to `PATH` but a server started by launchd does not
/// inherit.
const SYSTEM_TOOL_DIRS: [&str; 2] = ["/opt/homebrew/bin", "/usr/local/bin"];
const HOME_TOOL_DIRS: [&str; 5] = [
    ".local/bin",
    ".bun/bin",
    ".cargo/bin",
    ".volta/bin",
    ".npm-global/bin",
];

pub struct Output {
    pub status: String,
    pub stdout: String,
    pub stderr: String,
}

/// Canonicalized temp directories used alongside workspaces for file-tool checks.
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

/// Pinned missions can write only to the Space and the system's temporary folders.
pub fn space_write_roots(folder: &Path) -> Vec<PathBuf> {
    let mut roots = temp_roots();
    roots.push(folder.to_owned());
    roots
}

/// `PATH` for an agent shell: existing `PATH` entries followed by user toolchain folders missing
/// from launchd's `PATH`. Never injects the `rushdino` CLI binary directory.
pub fn shell_path() -> OsString {
    let mut dirs: Vec<PathBuf> =
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    for dir in tool_dirs(home.as_deref()) {
        if dir.is_dir() && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    std::env::join_paths(&dirs).unwrap_or_else(|_| std::env::var_os("PATH").unwrap_or_default())
}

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

/// The OS guard a bot's command runs under: the runtime home whose private state it may not
/// reach, and the fence of what it may write and connect to.
#[derive(Debug, Clone)]
pub struct ShellGuard {
    pub home: PathBuf,
    pub fence: rushdino_security::fence::Fence,
}

impl ShellGuard {
    /// The guard as it was before the fence: private state closed, the rest of the disk and the
    /// network open.
    pub fn open(home: &Path) -> Self {
        Self {
            home: home.to_path_buf(),
            fence: rushdino_security::fence::Fence::open(),
        }
    }
}

/// `sh -c command` for a shell a bot starts. With `guard`, it runs under the OS guard that
/// keeps the runtime home's private state out of reach and holds writes and connections to the
/// guard's fence: Seatbelt on macOS (`rushdino_security::shell_guard`), Landlock on Linux
/// (`rushdino_security::landlock_guard`); a guard that cannot be built refuses the command.
/// Windows has no such guard and runs plain `sh`, as does a Mac without `sandbox-exec` or a
/// Linux kernel without Landlock.
pub fn guarded_shell(
    command: &str,
    guard: Option<&ShellGuard>,
    workspace: Option<&Path>,
) -> Result<Command> {
    // A pinned Space never inherits general grants or a one-command guard exception.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let writable = workspace.map(space_write_roots);
    #[cfg(target_os = "macos")]
    if let Some(guard) = guard {
        use rushdino_security::confinement::SANDBOX_EXEC;
        if Path::new(SANDBOX_EXEC).is_file() {
            let user_home = std::env::var_os("HOME").map(PathBuf::from);
            let profile = match writable.as_deref() {
                Some(roots) => rushdino_security::shell_guard::profile_for_space(
                    &guard.home,
                    user_home.as_deref(),
                    roots,
                    guard.fence.proxied_network,
                ),
                None => rushdino_security::shell_guard::profile(
                    &guard.home,
                    user_home.as_deref(),
                    &guard.fence,
                ),
            }
            .map_err(|error| {
                AppError::Agent(format!("the shell guard could not be set up: {error}"))
            })?;
            let mut command_line = Command::new(SANDBOX_EXEC);
            command_line
                .arg("-p")
                .arg(profile)
                .args(["/bin/sh", "-c", command]);
            return Ok(command_line);
        }
        static WARNED: std::sync::Once = std::sync::Once::new();
        WARNED.call_once(|| {
            tracing::warn!("{SANDBOX_EXEC} is missing; bot shells run without the OS guard");
        });
    }
    #[cfg(target_os = "linux")]
    if let Some(guard) = guard {
        use rushdino_security::landlock_guard;
        if landlock_guard::available() {
            let user_home = std::env::var_os("HOME").map(PathBuf::from);
            let ruleset = match writable.as_deref() {
                Some(roots) => landlock_guard::fenced_ruleset(
                    &guard.home,
                    user_home.as_deref(),
                    roots,
                    guard.fence.proxied_network,
                ),
                None => landlock_guard::ruleset(&guard.home, user_home.as_deref(), &guard.fence),
            }
            .map_err(|error| {
                AppError::Agent(format!("the shell guard could not be set up: {error}"))
            })?;
            let mut command_line = Command::new("/bin/sh");
            command_line.args(["-c", command]);
            // SAFETY: `restrict_self` makes only async-signal-safe system calls.
            unsafe {
                command_line.pre_exec(move || landlock_guard::restrict_self(&ruleset));
            }
            return Ok(command_line);
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let _ = guard;
    if workspace.is_some() {
        return Err(AppError::Agent(
            "This host cannot enforce the Space write fence. Use a connected file tool for this format."
                .into(),
        ));
    }
    // Windows has no `/bin`; its `sh` comes from `PATH` (Git for Windows).
    let mut command_line = Command::new(if cfg!(windows) { "sh" } else { "/bin/sh" });
    command_line.args(["-c", command]);
    Ok(command_line)
}

/// The environment of a command the server starts: the operator API secret removed, the
/// managed toolchain `PATH`, then `env`; a bot's command (`for_bot`) keeps only the variables
/// [`rushdino_security::bot_env::keeps`].
pub fn set_env(command: &mut Command, env: &[(String, String)], for_bot: bool) {
    if for_bot {
        command
            .env_clear()
            .envs(rushdino_security::bot_env::inherited());
    }
    command
        .env_remove(rushdino_common::config::API_SECRET_ENV)
        .env("PATH", shell_path())
        .envs(
            env.iter()
                .map(|(key, value)| (key.as_str(), value.as_str())),
        );
}

/// Output that shows a command tried to start a Seatbelt sandbox inside the shell guard.
pub const NESTED_SANDBOX: &str = "sandbox_apply: Operation not permitted";

/// What a bot is told when a command's own macOS sandbox could not start inside the guard.
pub const NESTED_SANDBOX_HINT: &str =
    "hint: this command's macOS sandbox cannot start inside RushDino's shell guard. \
     Keep the guard in place. Use an authorized alternative or report the blocked step.";

/// Runs `sh -c command` in `cwd` with the operator API secret stripped, the managed toolchain
/// `PATH`, and a dedicated Unix process group killed on timeout or future cancellation; with
/// `runtime_home`, under the OS guard on bot shells ([`guarded_shell`]) with the open fence.
pub async fn run_shell(
    command: &str,
    cwd: &Path,
    timeout: Duration,
    runtime_home: Option<&Path>,
) -> Result<Output> {
    let guard = runtime_home.map(ShellGuard::open);
    run_shell_with_env(command, cwd, timeout, guard.as_ref(), &[], false, None).await
}

/// [`run_shell`] with `env` added to the command's environment. A bot's command (`for_bot`)
/// starts from [`rushdino_security::bot_env::inherited`] instead of the server's whole
/// environment, so credentials exported to the server stay out of it.
pub async fn run_shell_with_env(
    command: &str,
    cwd: &Path,
    timeout: Duration,
    guard: Option<&ShellGuard>,
    env: &[(String, String)],
    for_bot: bool,
    workspace: Option<&Path>,
) -> Result<Output> {
    let mut child = guarded_shell(command, guard, workspace)?;
    set_env(&mut child, env, for_bot);
    child
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    child.process_group(0);

    let mut child = child
        .spawn()
        .map_err(|error| AppError::Agent(format!("shell_exec failed: {error}")))?;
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
                tracing::warn!(%error, "shell kill failed");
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

/// Maximum in-flight bytes retained per stream (`stdout` / `stderr`) before head+tail truncation.
const MAX_DRAIN_BYTES: usize = 1_048_576;
const DRAIN_HEAD_BYTES: usize = MAX_DRAIN_BYTES / 2;
const DRAIN_TAIL_BYTES: usize = MAX_DRAIN_BYTES - DRAIN_HEAD_BYTES;

#[derive(Default)]
struct BoundedBuffer {
    head: Vec<u8>,
    tail: VecDeque<u8>,
    omitted_bytes: usize,
}

impl BoundedBuffer {
    fn push(&mut self, bytes: &[u8]) {
        if self.omitted_bytes == 0 && self.head.len() + bytes.len() <= MAX_DRAIN_BYTES {
            self.head.extend_from_slice(bytes);
            return;
        }
        let mut rest = bytes;
        if self.omitted_bytes == 0 {
            if self.head.len() < DRAIN_HEAD_BYTES {
                let take = (DRAIN_HEAD_BYTES - self.head.len()).min(rest.len());
                self.head.extend_from_slice(&rest[..take]);
                rest = &rest[take..];
            }
            if self.head.len() > DRAIN_HEAD_BYTES {
                let overflow = self.head.split_off(DRAIN_HEAD_BYTES);
                self.push_tail(&overflow);
            }
        }
        self.push_tail(rest);
    }

    fn push_tail(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        if bytes.len() >= DRAIN_TAIL_BYTES {
            self.omitted_bytes = self
                .omitted_bytes
                .saturating_add(self.tail.len())
                .saturating_add(bytes.len() - DRAIN_TAIL_BYTES);
            self.tail.clear();
            self.tail.extend(&bytes[bytes.len() - DRAIN_TAIL_BYTES..]);
            return;
        }
        let overflow = (self.tail.len() + bytes.len()).saturating_sub(DRAIN_TAIL_BYTES);
        if overflow > 0 {
            self.tail.drain(..overflow);
            self.omitted_bytes = self.omitted_bytes.saturating_add(overflow);
        }
        self.tail.extend(bytes);
    }

    fn into_string(mut self) -> String {
        if self.omitted_bytes == 0 {
            return String::from_utf8_lossy(&self.head).into_owned();
        }
        let head = String::from_utf8_lossy(&self.head);
        let tail_slice = self.tail.make_contiguous();
        let tail = String::from_utf8_lossy(tail_slice);
        format!(
            "{head}\n[... {} bytes omitted ...]\n{tail}",
            self.omitted_bytes
        )
    }
}

struct Drain {
    buffer: Arc<Mutex<BoundedBuffer>>,
    task: tokio::task::JoinHandle<()>,
}

fn drain<R: tokio::io::AsyncRead + Unpin + Send + 'static>(reader: Option<R>) -> Drain {
    let buffer = Arc::new(Mutex::new(BoundedBuffer::default()));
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
                .push(&chunk[..read]);
        }
    });
    Drain { buffer, task }
}

impl Drain {
    async fn finish(self) -> String {
        let mut task = self.task;
        if tokio::time::timeout(Duration::from_secs(2), &mut task)
            .await
            .is_err()
        {
            task.abort();
        }
        let buffer = std::mem::take(&mut *self.buffer.lock().unwrap_or_else(|e| e.into_inner()));
        buffer.into_string()
    }
}

/// Catch direct delegation mistakes, including pipelines and common wrappers.
/// This routing check does not interpret shell expansions or scripts.
pub(crate) fn check_server_coding_cli(command: &str) -> Result<()> {
    static TOKENS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"(?m)[;&|\n()]|#[^\n]*|(?:'[^']*'|"[^"]*"|\\.|[^\s;&|()<>'"\\])+"#)
            .unwrap()
    });
    let mut at_command = true;
    for token in TOKENS.find_iter(command) {
        let word = token.as_str();
        if matches!(word, ";" | "&" | "|" | "\n" | "(" | ")") {
            at_command = true;
            continue;
        }
        if !at_command || word.contains('=') || word.starts_with('-') {
            continue;
        }
        let name = word
            .trim_matches(['\'', '"'])
            .rsplit('/')
            .next()
            .unwrap_or("");
        match name {
            "codex" | "claude" | "agy" | "opencode" => {
                return Err(AppError::Validation(
                    "Work on server files directly. Do not retry a coding CLI through a script. \
                     Use a connected desktop device with an explicit local cwd when running local commands."
                        .into(),
                ));
            }
            "env" | "command" | "exec" | "nohup" | "sudo" | "npx" | "time" | "!" | "if"
            | "then" | "elif" | "else" | "while" | "until" | "do" | "{" => {}
            _ => at_command = false,
        }
    }
    Ok(())
}

/// Returns `true` if the command appears to reference a credential file.
/// This is best-effort — it blocks naive attempts but is not exhaustive.
pub fn references_sensitive_file(command: &str) -> bool {
    let cmd = command.to_lowercase();
    cmd.contains("credentials.toml") || names_an_env_file(&cmd)
}

/// `.env`, `.env.local`, `.envrc` or `prod.env`, but not `os.environ`: the
/// match must start a name or end one. An env template (`.env.example`) holds
/// no secret, but a command naming one and a real env file still names the latter.
fn names_an_env_file(cmd: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    cmd.match_indices(".env").any(|(at, needle)| {
        let rest = &cmd[at + needle.len()..];
        let starts_name = !cmd[..at].chars().next_back().is_some_and(word);
        let ends_name = !rest.chars().next().is_some_and(word);
        (starts_name || ends_name) && !names_an_env_template(rest)
    })
}

/// Whether the text after a `.env` match ends a template name such as `.env.example`
/// (not `.env.example.local`, which the file tools also treat as a real env file).
fn names_an_env_template(rest: &str) -> bool {
    let Some(suffix) = rest.strip_prefix('.') else {
        return false;
    };
    let end = suffix
        .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.' || c == '-'))
        .unwrap_or(suffix.len());
    crate::file_edit_ops::is_env_template_suffix(&suffix[..end])
}

#[cfg(test)]
#[path = "shell_runner_tests.rs"]
mod tests;
