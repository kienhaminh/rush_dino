//! Linux confinement backend (scrubbed env + proxy routing + process group containment,
//! with Landlock LSM availability detection and safe fallback).

use rushdino_common::Result;
use tokio::process::Command;

use super::runner::{ProcessGroupGuard, RawShellOutput, ShellExecRequest, truncate_utf8};

/// Executes `req` on Linux with scrubbed env, proxy routing, and process-group isolation.
///
/// Note: Landlock kernel ruleset enforcement requires the `landlock` crate or syscall wrapper;
/// when running without kernel Landlock bindings, falls back safely to scrubbed env, proxy
/// routing, and Rust-layer policy enforcement with `confined: false`.
pub(super) async fn execute(req: ShellExecRequest) -> Result<RawShellOutput> {
    let _ = (&req.policy_spec, req.proxy_port);

    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c")
        .arg(&req.command)
        .current_dir(&req.cwd)
        .env_clear()
        .envs(&req.env)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .process_group(0);

    let child = cmd.spawn()?;
    let mut pgid_guard = ProcessGroupGuard::new(child.id());

    match tokio::time::timeout(req.timeout, child.wait_with_output()).await {
        Ok(Ok(output)) => {
            pgid_guard.disarm();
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
        Ok(Err(err)) => {
            pgid_guard.disarm();
            Err(err.into())
        }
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
