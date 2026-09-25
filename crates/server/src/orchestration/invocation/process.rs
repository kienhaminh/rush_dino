use std::time::Duration;

use rushdino_common::orchestration::FakeProbeConfig;
use std::process::Stdio;
use tokio::{
    process::{Child, Command},
    time::Instant,
};

use super::{run::RawOutcome, OwnedProcessIdentity};

const CLEANUP_TIMEOUT: Duration = Duration::from_secs(2);
const GROUP_POLL_INTERVAL: Duration = Duration::from_millis(10);

/// Build the fixture child with an explicitly reconstructed environment and fixed argv.
pub(super) async fn fixture_command(
    config: &FakeProbeConfig,
    args: &[&str],
) -> Result<Command, &'static str> {
    let executable = match tokio::fs::metadata(&config.executable).await {
        Ok(metadata) if metadata.is_file() => &config.executable,
        Ok(_) => return Err("invalid_executable"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err("missing_executable");
        }
        Err(_) => return Err("executable_unavailable"),
    };
    let path = std::env::join_paths(&config.path).map_err(|_| "invalid_probe_context")?;
    let mut command = Command::new(executable);
    command
        .args(args)
        .current_dir(&config.home)
        .env_clear()
        .env("HOME", &config.home)
        .env("XDG_CONFIG_HOME", &config.config_dir)
        .env("PATH", path)
        .env("RUSHDINO_FIXTURE_ACCOUNT_ID", &config.account_id)
        .env("RUSHDINO_FIXTURE_KEYCHAIN_SCOPE", &config.keychain_scope)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.as_std_mut().process_group(0);
    }
    Ok(command)
}

#[cfg(unix)]
pub(super) struct ProcessGroupGuard {
    pgid: u32,
    armed: bool,
}

#[cfg(unix)]
impl ProcessGroupGuard {
    pub(super) fn new(pgid: u32) -> Self {
        Self { pgid, armed: true }
    }

    fn signal_kill(&self) -> bool {
        signal_group(self.pgid, libc::SIGKILL)
    }

    async fn is_gone(&self) -> bool {
        wait_group_gone(self.pgid, Duration::ZERO).await
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

#[cfg(unix)]
impl Drop for ProcessGroupGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = signal_group(self.pgid, libc::SIGKILL);
        }
    }
}

#[cfg(unix)]
pub(super) async fn stop_group_and_reap(child: &mut Child, group: &mut ProcessGroupGuard) -> bool {
    let signaled = group.signal_kill();
    let reaped = tokio::time::timeout(CLEANUP_TIMEOUT, child.wait())
        .await
        .is_ok_and(|result| result.is_ok());
    let gone = wait_group_gone(group.pgid, CLEANUP_TIMEOUT).await;
    if signaled && reaped && gone {
        group.disarm();
        true
    } else {
        false
    }
}

#[cfg(unix)]
pub(super) async fn ensure_group_stopped(
    child: &mut Child,
    group: &mut ProcessGroupGuard,
) -> (bool, bool) {
    if group.is_gone().await {
        group.disarm();
        return (true, false);
    }
    // A normally exiting leader may have left a detached descendant in its process
    // group. Stop it, but the caller discards the reply when cleanup was required.
    let signaled = group.signal_kill();
    let reaped = tokio::time::timeout(CLEANUP_TIMEOUT, child.wait())
        .await
        .is_ok_and(|result| result.is_ok());
    let gone = wait_group_gone(group.pgid, CLEANUP_TIMEOUT).await;
    if signaled && reaped && gone {
        group.disarm();
        (true, true)
    } else {
        (false, true)
    }
}

#[cfg(unix)]
async fn wait_group_gone(pgid: u32, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if !group_exists(pgid) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(GROUP_POLL_INTERVAL).await;
    }
}

#[cfg(unix)]
fn group_exists(pgid: u32) -> bool {
    let Ok(pgid) = libc::pid_t::try_from(pgid) else {
        return true;
    };
    // SAFETY: kill with signal zero only queries whether this process group exists.
    let result = unsafe { libc::kill(-pgid, 0) };
    result == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

#[cfg(unix)]
fn signal_group(pgid: u32, signal: libc::c_int) -> bool {
    let Ok(pgid) = libc::pid_t::try_from(pgid) else {
        return false;
    };
    // SAFETY: the negative pid targets only the process group created for our child.
    let result = unsafe { libc::kill(-pgid, signal) };
    result == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

#[cfg(not(unix))]
pub(super) async fn stop_child(child: &mut Child) -> bool {
    let _ = child.kill().await;
    let _ = tokio::time::timeout(CLEANUP_TIMEOUT, child.wait())
        .await
        .is_ok_and(|result| result.is_ok());
    // Direct-child reaping cannot prove that its descendants have stopped.
    false
}

pub(super) async fn failed_after_spawn(
    child: &mut Child,
    #[cfg(unix)] group: &mut ProcessGroupGuard,
    identity: OwnedProcessIdentity,
) -> RawOutcome {
    #[cfg(unix)]
    let stopped = stop_group_and_reap(child, group).await;
    #[cfg(not(unix))]
    let stopped = stop_child(child).await;
    RawOutcome {
        code: "process_io_unavailable",
        stdout: None,
        identity: Some(identity),
        process_stopped: stopped,
        effects_known: false,
    }
}
