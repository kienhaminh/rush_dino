use std::path::PathBuf;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    helpers::path::{display_relative, resolve_for_write, resolve_machine_path},
    react_loop::ToolOutput,
    sandbox::{AccessDecision, TurnSandbox},
    tool_registry::{Tool, parse_args},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WriteFileArgs {
    path: String,
    content: String,
}

/// Writes UTF-8 text content to a file inside the configured workspace root (or sandbox-allowed
/// path), creating missing parent directories as needed.
pub struct WriteFileTool {
    root_dir: PathBuf,
    sandbox: Option<TurnSandbox>,
}

impl WriteFileTool {
    pub fn new(root_dir: impl Into<PathBuf>) -> Self {
        Self {
            root_dir: root_dir.into(),
            sandbox: None,
        }
    }

    pub fn with_sandbox(mut self, sandbox: TurnSandbox) -> Self {
        self.sandbox = Some(sandbox);
        self
    }
}

#[async_trait]
impl Tool for WriteFileTool {
    fn name(&self) -> &str {
        "write_file"
    }

    fn description(&self) -> &str {
        "Write UTF-8 text content to a file inside the workspace root, creating parent directories if missing."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Relative or absolute destination path inside the workspace root."
                },
                "content": {
                    "type": "string",
                    "description": "Full text content to write."
                }
            },
            "required": ["path", "content"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value) -> ToolOutput {
        let parsed: WriteFileArgs = match parse_args(args) {
            Ok(v) => v,
            Err(err) => return err,
        };
        let path = if let Some(sandbox) = &self.sandbox {
            let resolved = match resolve_machine_path(&self.root_dir, &parsed.path) {
                Ok(p) => p,
                Err(msg) => return ToolOutput::err(msg),
            };
            match sandbox.check_write(&resolved) {
                AccessDecision::Allow => {
                    let _ = sandbox.snapshot_before_write(&resolved).await;
                    resolved
                }
                AccessDecision::Deny { reason, .. } => {
                    return ToolOutput::err(format!(
                        "Zone 0 sandbox denied writing '{}': {reason}. This path is protected and cannot be modified.",
                        parsed.path
                    ));
                }
                AccessDecision::NeedsGrant {
                    kind,
                    value,
                    reason,
                } => {
                    let _ = sandbox.record_pending(kind, &value, &reason).await;
                    return ToolOutput::err(format!(
                        "Sandbox protected folder: cannot write '{}' ({reason}). \
                         A pending approval request was recorded for '{value}'. \
                         Ask the Operator for permission in Settings › Sandbox or by naming the path in chat.",
                        parsed.path
                    ));
                }
            }
        } else {
            match resolve_for_write(&self.root_dir, &parsed.path) {
                Ok(p) => p,
                Err(msg) => return ToolOutput::err(msg),
            }
        };
        let parent = path.parent().unwrap_or(&self.root_dir);
        if let Err(e) = tokio::fs::create_dir_all(parent).await {
            return ToolOutput::err(format!(
                "failed to create parent directory for '{}': {e}",
                parsed.path
            ));
        }

        // Write into a sibling temp file and rename atomically so cancellation never leaves a
        // half-written destination file.
        let tmp_path = parent.join(format!(".rushdino-tmp-{}", Uuid::new_v4()));
        let mut tmp_guard = TempFileGuard(Some(tmp_path.clone()));
        if let Err(e) = tokio::fs::write(&tmp_path, parsed.content.as_bytes()).await {
            return ToolOutput::err(format!("failed to write '{}': {e}", parsed.path));
        }
        if let Err(e) = tokio::fs::rename(&tmp_path, &path).await {
            return ToolOutput::err(format!("failed to write '{}': {e}", parsed.path));
        }
        tmp_guard.0 = None;

        let rel = display_relative(&self.root_dir, &path);
        ToolOutput::ok(format!("wrote {} bytes to {rel}", parsed.content.len()))
    }
}

struct TempFileGuard(Option<PathBuf>);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}
