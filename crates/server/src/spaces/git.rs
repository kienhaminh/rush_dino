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
