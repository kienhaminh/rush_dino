use std::{path::Path, time::Duration};

use rushdino_common::orchestration::FakeProbeConfig;
use std::process::Stdio;
use tokio::{
    process::{Child, Command},
    time::Instant,
};

#[cfg(unix)]
use super::proc_table;
use super::{run::RawOutcome, OwnedProcessIdentity};

const CLEANUP_TIMEOUT: Duration = Duration::from_secs(2);
const GROUP_POLL_INTERVAL: Duration = Duration::from_millis(10);

/// Observe an interrupted launch without signaling or treating absence as no effect.
#[cfg(unix)]
pub(in crate::orchestration) fn inspect_recorded_group(
    pid: Option<u32>,
    marker: Option<&str>,
) -> &'static str {
    let Some(pid) = pid else {
        return "launch_window_unresolved";
    };
    match proc_table::info(pid) {
        Some(process)
            if Some(process.start.as_str()) == marker && process.pgid == pid && !process.zombie =>
        {
            "process_live_verified"
        }
        Some(_) => "process_ownership_unverifiable",
        None if pid_exists(pid) || group_exists(pid) => "process_ownership_unverifiable",
        None => "result_missing_process_gone",
    }
}

#[cfg(not(unix))]
pub(in crate::orchestration) fn inspect_recorded_group(
    _pid: Option<u32>,
    _marker: Option<&str>,
) -> &'static str {
    "process_ownership_unverifiable"
}

/// Build the fixture child with an explicitly reconstructed environment and fixed argv.
pub(super) async fn fixture_command(
    config: &FakeProbeConfig,
    args: &[&str],
    working_directory: Option<&Path>,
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
        .current_dir(working_directory.unwrap_or(&config.home))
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

/// Stop a running owned child and everything it started. Descendants are snapshotted
/// before signaling: once the leader dies, a descendant that left the process group is
/// reparented and can no longer be attributed. Any such survivor keeps the tree unknown;
/// it is reported, never signaled by PID.
#[cfg(unix)]
pub(super) async fn stop_tree(child: &mut Child, group: &mut ProcessGroupGuard) -> bool {
    let pgid = group.pgid;
    let escaped_candidates: Vec<_> = proc_table::descendants(pgid)
        .into_iter()
        .filter(|process| process.pgid != pgid)
        .collect();
    let stopped = stop_group_and_reap(child, group).await;
    let escaped = escaped_candidates.iter().any(proc_table::still_running);
    stopped && !escaped
}

/// Stop a recorded child this process no longer owns (e.g. after restart). Only a group
/// whose leader still carries the recorded start marker is signaled. A live group
/// without that leader may belong to a process that reused the PID during the gap,
/// so it is reported, never signaled; only a fully gone tree counts as stopped.
#[cfg(unix)]
pub(in crate::orchestration) async fn stop_recorded_group(
    pgid: u32,
    marker: Option<&str>,
) -> Result<(), &'static str> {
    match proc_table::info(pgid) {
        Some(leader) if Some(leader.start.as_str()) == marker && leader.pgid == pgid => {}
        Some(_) => return Err("process_ownership_unverifiable"),
        None if pid_exists(pgid) || group_exists(pgid) => {
            return Err("process_ownership_unverifiable")
        }
        None => return Ok(()),
    }
    let escaped_candidates: Vec<_> = proc_table::descendants(pgid)
        .into_iter()
        .filter(|process| process.pgid != pgid)
        .collect();
    if !(signal_group(pgid, libc::SIGKILL) && wait_group_gone(pgid, CLEANUP_TIMEOUT).await)
        || escaped_candidates.iter().any(proc_table::still_running)
    {
        return Err("process_tree_unknown");
    }
    Ok(())
}

#[cfg(not(unix))]
pub(in crate::orchestration) async fn stop_recorded_group(
    _pgid: u32,
    _marker: Option<&str>,
) -> Result<(), &'static str> {
    Err("process_ownership_unverifiable")
}

#[cfg(unix)]
fn pid_exists(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return true;
    };
    // SAFETY: signal zero only checks whether the PID exists.
    let result = unsafe { libc::kill(pid, 0) };
    result == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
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
    let stopped = stop_tree(child, group).await;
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
