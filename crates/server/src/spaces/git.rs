//! Hardened `git` runs used to list a Space folder that is a repository (`.gitignore` honoured).
//! Bots can write the folder's `.git`, so hooks, fsmonitor, lazy fetches and environment overrides
//! are all switched off, and every run has a time and output limit.

use std::path::Path;
use std::process::{Output, Stdio};
use std::time::Duration;

const COMMAND_TIMEOUT: Duration = Duration::from_secs(20);

const SAFE_GIT_ENV_REMOVALS: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
];

pub(crate) fn git(repo: &Path) -> tokio::process::Command {
    let mut command = tokio::process::Command::new("git");
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        // A bot can make the folder a fake partial clone whose "promisor" remote runs a command
        // on fetch; repo config cannot override this variable. `--no-lazy-fetch` (git >= 2.44)
        // makes an older git refuse to run rather than fetch.
        .env("GIT_NO_LAZY_FETCH", "1");
    for var in SAFE_GIT_ENV_REMOVALS {
        command.env_remove(var);
    }
    command
        .args([
            "--no-lazy-fetch",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "submodule.recurse=false",
        ])
        .arg("-C")
        .arg(repo)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    command
}

pub(crate) enum RunError {
    Missing,
    Failed,
}

/// Runs `command`, reading at most `max` bytes of its output; `true` when the output was cut.
pub(crate) async fn run_capped(
    mut command: tokio::process::Command,
    max: usize,
) -> Result<(Vec<u8>, bool), RunError> {
    use tokio::io::AsyncReadExt;
    command.stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = command.spawn().map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => RunError::Missing,
        _ => RunError::Failed,
    })?;
    let mut stdout = child.stdout.take().expect("stdout is piped");
    let work = async {
        let mut bytes = Vec::new();
        (&mut stdout)
            .take(max as u64 + 1)
            .read_to_end(&mut bytes)
            .await?;
        if bytes.len() > max {
            bytes.truncate(max);
            child.start_kill()?;
            child.wait().await?;
            return Ok((bytes, true));
        }
        let status = child.wait().await?;
        if status.success() {
            Ok((bytes, false))
        } else {
            Err(std::io::Error::other("git failed"))
        }
    };
    match tokio::time::timeout(COMMAND_TIMEOUT, work).await {
        Err(_) => Err(RunError::Failed),
        Ok(Err(_)) => Err(RunError::Failed),
        Ok(Ok(result)) => Ok(result),
    }
}

pub(crate) async fn run(mut command: tokio::process::Command) -> Result<Output, RunError> {
    match tokio::time::timeout(COMMAND_TIMEOUT, command.output()).await {
        Err(_) => Err(RunError::Failed),
        Ok(Err(err)) if err.kind() == std::io::ErrorKind::NotFound => Err(RunError::Missing),
        Ok(Err(_)) => Err(RunError::Failed),
        Ok(Ok(output)) if output.status.success() => Ok(output),
        Ok(Ok(_)) => Err(RunError::Failed),
    }
}

const CLONE_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const MAX_CLONE_URL: usize = 2048;

/// The folder name a clone of `url` gets: its last path step without `.git`; `None` when `url` is
/// not a remote a Space may clone (`https://`, `ssh://` or `user@host:path`, never a local path,
/// `file://` or a transport helper).
pub(crate) fn clone_name(url: &str) -> Option<String> {
    if url.is_empty()
        || url.len() > MAX_CLONE_URL
        || url.starts_with('-')
        || url.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let rest = if let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("ssh://"))
    {
        rest.split_once('/')?.1
    } else {
        // scp-like `user@host:path`; a `::` would name a transport helper.
        let (user_host, path) = url.split_once(':')?;
        let (user, host) = user_host.split_once('@')?;
        let plain = |s: &str| {
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        };
        if !plain(user) || !plain(host) || path.starts_with(':') || path.is_empty() {
            return None;
        }
        path
    };
    let last = rest.trim_end_matches('/').rsplit('/').next()?;
    let name = last.strip_suffix(".git").unwrap_or(last);
    let ok = !name.is_empty()
        && name != "."
        && name != ".."
        && !name.starts_with('.')
        && name.len() <= 255
        && !name.contains(['\\', '\0', '?', '#', '%']);
    ok.then(|| name.to_owned())
}

/// Clones `url` into the new folder `dest` with only the https and ssh transports, no prompts,
/// no hooks and no submodules; the partial folder is removed when it fails. The error carries the
/// end of git's own message.
pub(crate) async fn clone(url: &str, dest: &Path) -> Result<(), String> {
    use tokio::io::AsyncReadExt;
    let mut command = tokio::process::Command::new("git");
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1");
    for var in SAFE_GIT_ENV_REMOVALS {
        command.env_remove(var);
    }
    if std::env::var_os("GIT_SSH_COMMAND").is_none() {
        // Never wait for a passphrase or a host-key question nobody can answer.
        command.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    }
    command
        .args([
            "-c",
            "protocol.allow=never",
            "-c",
            "protocol.https.allow=always",
            "-c",
            "protocol.ssh.allow=always",
            "-c",
            "core.hooksPath=/dev/null",
            "clone",
            "--no-recurse-submodules",
            "--",
            url,
        ])
        .arg(dest)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = command.spawn().map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => "git is not installed on the server".to_owned(),
        _ => format!("could not start git: {err}"),
    })?;
    let mut stderr = child.stderr.take().expect("stderr is piped");
    let work = async {
        let mut message = Vec::new();
        let _ = (&mut stderr)
            .take(64 * 1024)
            .read_to_end(&mut message)
            .await;
        (child.wait().await, message)
    };
    let outcome = tokio::time::timeout(CLONE_TIMEOUT, work).await;
    if outcome.is_err() {
        let _ = child.kill().await;
    }
    let failure = match outcome {
        Err(_) => Some("the clone took over 10 minutes".to_owned()),
        Ok((Ok(status), _)) if status.success() => None,
        Ok((status, message)) => {
            let text = String::from_utf8_lossy(&message);
            let last = text
                .lines()
                .map(str::trim)
                .rfind(|line| !line.is_empty())
                .unwrap_or("git clone failed")
                .to_owned();
            Some(match status {
                Err(err) => format!("git clone failed: {err}"),
                Ok(_) => last,
            })
        }
    };
    match failure {
        None => Ok(()),
        Some(message) => {
            let _ = tokio::fs::remove_dir_all(dest).await;
            Err(message)
        }
    }
}

#[cfg(test)]
#[path = "git_tests.rs"]
mod tests;
