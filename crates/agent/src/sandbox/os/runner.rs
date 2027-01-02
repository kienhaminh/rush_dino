//! OS kernel confinement runner and shared child process helpers.

use std::{collections::BTreeMap, path::PathBuf, time::Duration};

use rushdino_common::Result;

#[cfg(target_os = "linux")]
use super::linux;
#[cfg(target_os = "macos")]
use super::macos;
#[cfg(target_os = "windows")]
use super::windows;
use crate::sandbox::policy::OsPolicySpec;

/// Parameters for executing one shell command under OS kernel confinement.
pub(crate) struct ShellExecRequest {
    pub(crate) command: String,
    pub(crate) cwd: PathBuf,
    pub(crate) env: BTreeMap<String, String>,
    pub(crate) proxy_port: u16,
    pub(crate) policy_spec: OsPolicySpec,
    pub(crate) timeout: Duration,
    pub(crate) max_output_bytes: usize,
}

/// Raw result returned by the OS confinement backend before proxy/pending enrichment.
pub(crate) struct RawShellOutput {
    pub(crate) exit_code: Option<i32>,
    pub(crate) stdout: String,
    pub(crate) stdout_truncated: bool,
    pub(crate) stderr: String,
    pub(crate) stderr_truncated: bool,
    pub(crate) timed_out: bool,
    pub(crate) confined: bool,
}

/// Platform-abstracted OS confinement runner; callers never branch by OS.
pub(crate) struct OsSandbox;

impl OsSandbox {
    pub(crate) async fn execute(req: ShellExecRequest) -> Result<RawShellOutput> {
        #[cfg(target_os = "macos")]
        {
            macos::execute(req).await
        }
        #[cfg(target_os = "linux")]
        {
            linux::execute(req).await
        }
        #[cfg(target_os = "windows")]
        {
            windows::execute(req).await
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        {
            execute_unconfined_fallback(req).await
        }
    }
}

pub(super) fn truncate_utf8(input: &str, max_bytes: usize) -> (String, bool) {
    if input.len() <= max_bytes {
        return (input.to_owned(), false);
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    (input[..end].to_owned(), true)
}

#[cfg(unix)]
pub(super) struct ProcessGroupGuard(Option<i32>);

#[cfg(unix)]
impl ProcessGroupGuard {
    pub(super) fn new(pid: Option<u32>) -> Self {
        Self(pid.and_then(|p| i32::try_from(p).ok()))
    }

    pub(super) fn disarm(&mut self) {
        self.0 = None;
    }
}

#[cfg(unix)]
impl Drop for ProcessGroupGuard {
    fn drop(&mut self) {
        if let Some(pgid) = self.0.take() {
            let _ = std::process::Command::new("kill")
                .args(["-s", "KILL", &format!("-{pgid}")])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
async fn execute_unconfined_fallback(req: ShellExecRequest) -> Result<RawShellOutput> {
    use tokio::process::Command;

    let mut cmd = Command::new("sh");
    cmd.arg("-c")
        .arg(&req.command)
        .current_dir(&req.cwd)
        .env_clear()
        .envs(&req.env)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);

    let child = cmd.spawn()?;
    match tokio::time::timeout(req.timeout, child.wait_with_output()).await {
        Ok(Ok(output)) => {
            let (stdout, stdout_truncated) = truncate_utf8(
                &String::from_utf8_lossy(&output.stdout),
                req.max_output_bytes,
            );
            let (stderr, stderr_truncated) = truncate_utf8(
                &String::from_utf8_lossy(&output.stderr),
                req.max_output_bytes,
            );
            Ok(RawShellOutput {
                exit_code: output.status.code(),
                stdout,
                stdout_truncated,
                stderr,
                stderr_truncated,
                timed_out: false,
                confined: false,
            })
        }
        Ok(Err(e)) => Err(e.into()),
        Err(_) => Ok(RawShellOutput {
            exit_code: None,
            stdout: String::new(),
            stdout_truncated: false,
            stderr: format!("command timed out after {}s", req.timeout.as_secs_f32()),
            stderr_truncated: false,
            timed_out: true,
            confined: false,
        }),
    }
}
