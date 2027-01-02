use std::path::PathBuf;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    constants::{READ_FILE_DEFAULT_LIMIT as DEFAULT_LIMIT, READ_FILE_MAX_LIMIT as MAX_LIMIT},
    helpers::path::{display_relative, resolve_existing, resolve_machine_path},
    react_loop::ToolOutput,
    sandbox::{AccessDecision, TurnSandbox},
    tool_registry::{Tool, parse_args},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadFileArgs {
    path: String,
    #[serde(default)]
    offset: Option<usize>,
    #[serde(default)]
    limit: Option<usize>,
}

/// Reads a UTF-8 text file inside the configured workspace root (or machine-wide under a
/// `TurnSandbox`) with numbered lines.
pub struct ReadFileTool {
    root_dir: PathBuf,
    sandbox: Option<TurnSandbox>,
}

impl ReadFileTool {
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
impl Tool for ReadFileTool {
    fn name(&self) -> &str {
        "read_file"
    }

    fn description(&self) -> &str {
        "Read a UTF-8 text file inside the workspace root with 1-indexed line numbers."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Relative or absolute path within the workspace root."
                },
                "offset": {
                    "type": "integer",
                    "minimum": 1,
                    "description": "1-indexed starting line number (default 1)."
                },
                "limit": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": MAX_LIMIT,
                    "description": "Maximum number of lines to return (default 200, max 2000)."
                }
            },
            "required": ["path"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value) -> ToolOutput {
        let parsed: ReadFileArgs = match parse_args(args) {
            Ok(v) => v,
            Err(err) => return err,
        };
        let path = if let Some(sandbox) = &self.sandbox {
            let resolved = match resolve_machine_path(&self.root_dir, &parsed.path) {
                Ok(p) => p,
                Err(msg) => return ToolOutput::err(msg),
            };
            match sandbox.check_read(&resolved) {
                AccessDecision::Allow => resolved,
                AccessDecision::Deny { reason, .. } => {
                    return ToolOutput::err(format!(
                        "Zone 0 sandbox denied reading '{}': {reason}. This path is protected and cannot be accessed.",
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
                        "Sandbox requires Operator approval to read '{}': {reason}. \
                         A pending approval request was recorded for '{value}'. \
                         Ask the Operator to approve it in Settings › Sandbox.",
                        parsed.path
                    ));
                }
            }
        } else {
            match resolve_existing(&self.root_dir, &parsed.path) {
                Ok(p) => p,
                Err(msg) => return ToolOutput::err(msg),
            }
        };
        if !path.exists() {
            return ToolOutput::err(format!("path '{}' does not exist", parsed.path));
        }
        if !path.is_file() {
            return ToolOutput::err(format!("'{}' is not a file", parsed.path));
        }

        let content = match tokio::fs::read_to_string(&path).await {
            Ok(text) => text,
            Err(e) => return ToolOutput::err(format!("failed to read '{}': {e}", parsed.path)),
        };

        let lines: Vec<&str> = content.lines().collect();
        let total = lines.len();
        let start = parsed.offset.unwrap_or(1).max(1);
        let limit = parsed.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
        let rel = display_relative(&self.root_dir, &path);

        if total == 0 {
            return ToolOutput::ok(format!("{rel} (empty file)"));
        }
        if start > total {
            return ToolOutput::err(format!(
                "offset {start} exceeds line count {total} for '{rel}'"
            ));
        }

        let start_idx = start - 1;
        let end_idx = start_idx.saturating_add(limit).min(total);
        let mut out = String::new();
        for (idx, line) in lines[start_idx..end_idx].iter().enumerate() {
            out.push_str(&format!("{}: {line}\n", start_idx + idx + 1));
        }
        if end_idx < total {
            out.push_str(&format!(
                "... truncated ({} more lines; next offset: {})",
                total - end_idx,
                end_idx + 1
            ));
        } else if out.ends_with('\n') {
            out.pop();
        }
        ToolOutput::ok(out)
    }
}
