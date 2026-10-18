//! Environment commands under the shell fence: writes confined to the worktree, each command in
//! its own process group so stopping it reaches the servers it started.
use std::{
    fs::File,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use tokio::{net::TcpStream, process::Child, process::Command};

use rushdino_agent::seatbelt;
use rushdino_common::{init, AppError, Result};

const STOP_GRACE: Duration = Duration::from_secs(2);

pub(crate) struct Launch<'a> {
    pub run: &'a str,
    pub worktree: &'a Path,
    pub log: &'a Path,
    pub env: Vec<(String, String)>,
}

fn command(launch: &Launch<'_>) -> Result<Command> {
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
        .envs(launch.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(Stdio::from(log.try_clone()?))
        .stderr(Stdio::from(log))
        .process_group(0)
        .kill_on_drop(true);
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

/// A service process kept until it is stopped.
pub(crate) struct Running {
    pub child: Child,
    pub pgid: u32,
}

pub(crate) fn start(launch: Launch<'_>) -> Result<Running> {
    let child = command(&launch)?.spawn()?;
    let pgid = child
        .id()
        .ok_or_else(|| AppError::Agent("service exited before it could be tracked".into()))?;
    Ok(Running { child, pgid })
}

/// Waits until `port` accepts connections and, with `http`, answers below 500.
pub(crate) async fn wait_ready(
    running: &mut Running,
    port: u16,
    http: Option<&str>,
    timeout: Duration,
    log: &Path,
) -> Result<()> {
    let deadline = tokio::time::Instant::now() + timeout;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| AppError::Agent(e.to_string()))?;
    loop {
        if let Some(status) = running.child.try_wait()? {
            return Err(AppError::Validation(format!(
                "service exited with {status} before it was ready:\n{}",
                tail(log, 20)
            )));
        }
        let accepting = TcpStream::connect(("127.0.0.1", port)).await.is_ok();
        let answered = match (accepting, http) {
            (false, _) => false,
            (true, None) => true,
            (true, Some(path)) => client
                .get(format!("http://127.0.0.1:{port}{path}"))
                .send()
                .await
                .is_ok_and(|r| r.status().as_u16() < 500),
        };
        if answered {
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(AppError::Validation(format!(
                "service did not answer on port {port} within {}s:\n{}",
                timeout.as_secs(),
                tail(log, 20)
            )));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// SIGTERM to the group, then SIGKILL after a grace period.
pub(crate) async fn stop_group(pgid: u32, child: &mut Child) {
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
