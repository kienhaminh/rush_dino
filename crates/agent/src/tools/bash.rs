use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::process::Command;

use crate::{
    constants::{
        BASH_DEFAULT_MAX_OUTPUT_BYTES as DEFAULT_MAX_OUTPUT_BYTES,
        BASH_DEFAULT_TIMEOUT_SECS as DEFAULT_TIMEOUT_SECS,
        BASH_MAX_TIMEOUT_SECS as MAX_TIMEOUT_SECS, BASH_MIN_TIMEOUT_SECS as MIN_TIMEOUT_SECS,
    },
    helpers::path::{resolve_existing, resolve_machine_path},
    react_loop::ToolOutput,
    sandbox::{AccessDecision, TurnSandbox},
    tool_registry::{Tool, parse_args},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BashArgs {
    command: String,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    timeout_secs: Option<u64>,
}

/// Executes a shell command via `sh -c` inside the configured workspace directory (or under OS
/// kernel confinement when a `TurnSandbox` is attached).
pub struct BashTool {
    work_dir: PathBuf,
    default_timeout: Duration,
    max_output_bytes: usize,
    sandbox: Option<TurnSandbox>,
}

impl BashTool {
    pub fn new(work_dir: impl Into<PathBuf>) -> Self {
        Self {
            work_dir: work_dir.into(),
            default_timeout: Duration::from_secs(DEFAULT_TIMEOUT_SECS),
            max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES,
            sandbox: None,
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.default_timeout = timeout;
        self
    }

    pub fn with_max_output_bytes(mut self, max_bytes: usize) -> Self {
        self.max_output_bytes = max_bytes;
        self
    }

    pub fn with_sandbox(mut self, sandbox: TurnSandbox) -> Self {
        self.sandbox = Some(sandbox);
        self
    }
}

#[async_trait]
impl Tool for BashTool {
    fn name(&self) -> &str {
        "bash"
    }

    fn description(&self) -> &str {
        "Run a shell command with `sh -c` inside the workspace directory."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "command": {
                    "type": "string",
                    "description": "Shell command to run."
                },
                "cwd": {
                    "type": "string",
                    "description": "Optional working directory inside the workspace root."
                },
                "timeout_secs": {
                    "type": "integer",
                    "minimum": MIN_TIMEOUT_SECS,
                    "maximum": MAX_TIMEOUT_SECS,
                    "description": "Timeout in seconds (default 30, clamped to 1..=300)."
                }
            },
            "required": ["command"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value) -> ToolOutput {
        let parsed: BashArgs = match parse_args(args) {
            Ok(v) => v,
            Err(err) => return err,
        };
        if parsed.command.trim().is_empty() {
            return ToolOutput::err("command must not be empty");
        }

        let timeout = match parsed.timeout_secs {
            Some(secs) => Duration::from_secs(secs.clamp(MIN_TIMEOUT_SECS, MAX_TIMEOUT_SECS)),
            None => self.default_timeout,
        };

        if let Some(sandbox) = &self.sandbox {
            let cwd = match parsed.cwd.as_deref() {
                Some(dir) => {
                    let resolved = match resolve_machine_path(&self.work_dir, dir) {
                        Ok(p) => p,
                        Err(msg) => return ToolOutput::err(msg),
                    };
                    match sandbox.check_read(&resolved) {
                        AccessDecision::Allow => {}
                        AccessDecision::Deny { reason, .. } => {
                            return ToolOutput::err(format!(
                                "Zone 0 sandbox denied cwd '{dir}': {reason}. This path is protected and cannot be accessed."
                            ));
                        }
                        AccessDecision::NeedsGrant {
                            kind,
                            value,
                            reason,
                        } => {
                            let _ = sandbox.record_pending(kind, &value, &reason).await;
                            return ToolOutput::err(format!(
                                "Sandbox requires Operator approval for cwd '{dir}': {reason}. \
                                 Ask the Operator to approve '{value}' in Settings › Sandbox."
                            ));
                        }
                    }
                    if !resolved.is_dir() {
                        return ToolOutput::err(format!("cwd '{dir}' is not a directory"));
                    }
                    resolved
                }
                None => self.work_dir.clone(),
            };

            if sandbox.check_write(&cwd).is_allowed() {
                let _ = sandbox.snapshot_before_write(&cwd).await;
            }

            let outcome = match sandbox
                .run_shell(&parsed.command, Some(&cwd), timeout, self.max_output_bytes)
                .await
            {
                Ok(out) => out,
                Err(e) => return ToolOutput::err(format!("failed to run command: {e}")),
            };
            if outcome.timed_out {
                return ToolOutput::err(format!(
                    "command timed out after {}s",
                    timeout.as_secs_f32()
                ));
            }

            let mut formatted = format_output(
                outcome.exit_code,
                (&outcome.stdout, outcome.stdout_truncated),
                (&outcome.stderr, outcome.stderr_truncated),
            );
            let mut notes = Vec::new();
            if !outcome.blocked_hosts.is_empty() {
                let hosts = outcome.blocked_hosts.join(", ");
                notes.push(format!(
                    "Sandbox blocked outbound connection to host(s): {hosts}. \
                     A pending approval request was recorded. Ask the Operator to allow the host \
                     in Settings › Sandbox or by naming the URL in chat."
                ));
            }
            if let Some(path_hint) = &outcome.blocked_path_hint {
                let hint_path = Path::new(path_hint);
                match (
                    sandbox.check_read(hint_path),
                    sandbox.check_write(hint_path),
                ) {
                    (AccessDecision::Deny { reason, .. }, _)
                    | (_, AccessDecision::Deny { reason, .. }) => {
                        notes.push(format!(
                            "Zone 0 sandbox denied access to '{path_hint}': {reason}. \
                             This path is protected and cannot be accessed or granted."
                        ));
                    }
                    (
                        _,
                        AccessDecision::NeedsGrant {
                            kind,
                            value,
                            reason,
                        },
                    ) => {
                        let _ = sandbox.record_pending(kind, &value, &reason).await;
                        notes.push(format!(
                            "Sandbox protected folder denied writing '{path_hint}' ({reason}). \
                             A pending approval request was recorded for '{value}'. \
                             Ask the Operator to approve it in Settings › Sandbox or by naming the path in chat."
                        ));
                    }
                    _ => {
                        notes.push(format!(
                            "Sandbox denied access to '{path_hint}'. Ask the Operator if access is needed."
                        ));
                    }
                }
            }
            if !notes.is_empty() {
                formatted.push('\n');
                formatted.push_str(&notes.join("\n"));
            }

            return if outcome.exit_code == Some(0) && outcome.blocked_hosts.is_empty() {
                ToolOutput::ok(formatted)
            } else {
                ToolOutput::err(formatted)
            };
        }

        let cwd = match parsed.cwd.as_deref() {
            Some(dir) => match resolve_existing(&self.work_dir, dir) {
                Ok(path) if path.is_dir() => path,
                Ok(_) => return ToolOutput::err(format!("cwd '{dir}' is not a directory")),
                Err(msg) => return ToolOutput::err(msg),
            },
            None => self.work_dir.clone(),
        };

        let mut cmd = Command::new("sh");
        cmd.arg("-c")
            .arg(&parsed.command)
            .current_dir(&cwd)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        cmd.process_group(0);

        let child = match cmd.spawn() {
            Ok(child) => child,
            Err(e) => return ToolOutput::err(format!("failed to run command: {e}")),
        };
        #[cfg(unix)]
        let mut pgid_guard = ProcessGroupGuard::new(child.id());

        let output = match tokio::time::timeout(timeout, child.wait_with_output()).await {
            Ok(Ok(out)) => {
                #[cfg(unix)]
                pgid_guard.disarm();
                out
            }
            Ok(Err(e)) => {
                #[cfg(unix)]
                pgid_guard.disarm();
                return ToolOutput::err(format!("failed to run command: {e}"));
            }
            Err(_) => {
                return ToolOutput::err(format!(
                    "command timed out after {}s",
                    timeout.as_secs_f32()
                ));
            }
        };

        let stdout_raw = String::from_utf8_lossy(&output.stdout);
        let stderr_raw = String::from_utf8_lossy(&output.stderr);
        let stdout = truncate_utf8(&stdout_raw, self.max_output_bytes);
        let stderr = truncate_utf8(&stderr_raw, self.max_output_bytes);
        let formatted = format_output(output.status.code(), stdout, stderr);

        if output.status.success() {
            ToolOutput::ok(formatted)
        } else {
            ToolOutput::err(formatted)
        }
    }
}

fn format_output(code: Option<i32>, stdout: (&str, bool), stderr: (&str, bool)) -> String {
    let mut parts = Vec::new();
    if let Some(code) = code {
        if code != 0 {
            parts.push(format!("exit_code: {code}"));
        }
    } else {
        parts.push("exit_code: terminated by signal".to_owned());
    }
    if !stdout.0.is_empty() {
        let suffix = if stdout.1 {
            "\n... (stdout truncated)"
        } else {
            ""
        };
        parts.push(format!("{}{suffix}", stdout.0));
    }
    if !stderr.0.is_empty() {
        let suffix = if stderr.1 {
            "\n... (stderr truncated)"
        } else {
            ""
        };
        parts.push(format!("stderr:\n{}{suffix}", stderr.0));
    }
    if parts.is_empty() {
        "(no output)".to_owned()
    } else {
        parts.join("\n")
    }
}

fn truncate_utf8(input: &str, max_bytes: usize) -> (&str, bool) {
    if input.len() <= max_bytes {
        return (input, false);
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    (&input[..end], true)
}

#[cfg(unix)]
struct ProcessGroupGuard(Option<i32>);

#[cfg(unix)]
impl ProcessGroupGuard {
    fn new(pid: Option<u32>) -> Self {
        Self(pid.and_then(|p| i32::try_from(p).ok()))
    }

    fn disarm(&mut self) {
        self.0 = None;
    }
}

#[cfg(unix)]
impl Drop for ProcessGroupGuard {
    fn drop(&mut self) {
        if let Some(pgid) = self.0.take() {
            // Send SIGKILL to the negative process group ID so background subshells and
            // child processes spawned under `process_group(0)` never survive cancellation.
            let _ = std::process::Command::new("kill")
                .args(["-s", "KILL", &format!("-{pgid}")])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
    }
}
