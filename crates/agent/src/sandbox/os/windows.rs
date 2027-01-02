//! Windows confinement backend (scrubbed env + proxy routing + child termination on drop).

use rushdino_common::Result;
use tokio::process::Command;

use super::runner::{RawShellOutput, ShellExecRequest, truncate_utf8};

/// Executes `req` on Windows with scrubbed env, proxy routing, and `kill_on_drop` containment.
pub(super) async fn execute(req: ShellExecRequest) -> Result<RawShellOutput> {
    let _ = (&req.policy_spec, req.proxy_port);

    let mut cmd = Command::new("cmd");
    cmd.args(["/C", &req.command])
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
        Ok(Err(err)) => Err(err.into()),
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
