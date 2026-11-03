//! Environment setup and seed under the shell fence, with a cleared environment: writes confined to the worktree and the home caches,
//! each command in its own process group so a timeout reaches what it started.
use std::{
    fs::File,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use tokio::{process::Child, process::Command};

use rushdino_agent::seatbelt;
use rushdino_common::{init, AppError, Result};

#[cfg(unix)]
const STOP_GRACE: Duration = Duration::from_secs(2);

#[cfg(test)]
#[path = "process_tests.rs"]
mod tests;

pub(crate) struct Launch<'a> {
    pub run: &'a str,
    pub worktree: &'a Path,
    pub log: &'a Path,
    pub env: Vec<(String, String)>,
}

fn command(launch: &Launch<'_>) -> Result<Command> {
    if cfg!(windows) {
        return Err(AppError::Validation(
            "environment setup needs a confined process backend, unavailable on Windows".into(),
        ));
    }
    let shell = Path::new("/bin/sh");
    let mut command = if seatbelt::available() {
        let fence =
            seatbelt::Fence::for_workspace(launch.worktree, &init::canonical_home_dir(), &[]);
        seatbelt::fenced_command(shell, &fence)
    } else {
        Command::new(shell)
    };
    let log = File::options().create(true).append(true).open(launch.log)?;
    command
        .arg("-c")
        .arg(launch.run)
        .current_dir(launch.worktree)
        // The server's own variables (provider keys, a database admin URL) stay out.
        .env_clear()
        .envs(
            super::supervised::PASSED
                .iter()
                .filter_map(|name| Some((*name, std::env::var_os(name)?))),
        )
        .envs(launch.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(Stdio::from(log.try_clone()?))
        .stderr(Stdio::from(log))
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    Ok(command)
}

/// Runs a setup command to completion; the error carries the end of its log.
pub(crate) async fn run_to_end(launch: Launch<'_>, timeout: Duration) -> Result<()> {
    let mut child = command(&launch)?.spawn()?;
    let pgid = child.id();
    match tokio::time::timeout(timeout, child.wait()).await {
        Ok(status) => {
            let status = status?;
            if status.success() {
                return Ok(());
            }
            Err(AppError::Validation(format!(
                "setup `{}` exited with {status}:\n{}",
                launch.run,
                tail(launch.log, 20)
            )))
        }
        Err(_) => {
            if let Some(pgid) = pgid {
                stop_group(pgid, &mut child).await;
            }
            Err(AppError::Validation(format!(
                "setup `{}` did not finish within {}s",
                launch.run,
                timeout.as_secs()
            )))
        }
    }
}

/// SIGTERM to the group, then SIGKILL after a grace period.
#[cfg(unix)]
async fn stop_group(pgid: u32, child: &mut Child) {
    let Ok(group) = i32::try_from(pgid) else {
        return;
    };
    // SAFETY: killpg only sends a signal; the group was created for this child.
    unsafe { libc::killpg(group, libc::SIGTERM) };
    if tokio::time::timeout(STOP_GRACE, child.wait())
        .await
        .is_err()
    {
        // SAFETY: as above.
        unsafe { libc::killpg(group, libc::SIGKILL) };
        let _ = child.wait().await;
    } else {
        // Children that ignored SIGTERM after their leader exited.
        // SAFETY: as above.
        unsafe { libc::killpg(group, libc::SIGKILL) };
    }
}

#[cfg(windows)]
async fn stop_group(_pgid: u32, child: &mut Child) {
    let _ = child.kill().await;
    let _ = child.wait().await;
}

/// A free loopback port; another process may still take it before the service binds.
pub(crate) fn free_port() -> Result<u16> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    Ok(listener.local_addr()?.port())
}

/// The last `lines` lines of `path`.
pub(crate) fn tail(path: &Path, lines: usize) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

pub(crate) fn log_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.log"))
}
