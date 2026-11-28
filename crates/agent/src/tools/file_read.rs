use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};
use rushdino_security::validation::validate_path;

use crate::{
    file_edit_ops,
    file_state::{session_key, FileStateStore},
    tool_registry::Tool,
    runtime_context::current_tool_execution_context,
};

/// Default maximum number of lines returned per read.
const DEFAULT_LIMIT: usize = 2000;

pub struct FileReadTool {
    /// Home directory (~/.rushdino). Relative paths are resolved here so that
    /// sub-paths like `memory/daily/YYYY-MM-DD.md` or `documents/foo.txt` work
    /// without requiring the caller to supply an absolute path.
    home_dir: PathBuf,
    states: Arc<FileStateStore>,
}

impl FileReadTool {
    pub fn new(home_dir: PathBuf, states: Arc<FileStateStore>) -> Self {
        Self { home_dir, states }
    }

    async fn read(&self, path: &Path, offset: usize, limit: usize) -> Result<String> {
        let session = session_key(current_tool_execution_context().as_ref());
        file_edit_ops::read_file(&self.states, &session, path, offset, limit).await
    }
}

/// The root a relative `read` path resolves from: the agent's workspace when the
/// file exists there, so it reads what `edit` and `write` would change, else the
/// home, so memory and Documents paths do not shift with the workspace.
pub(crate) fn read_root(home: &Path, relative: &str) -> PathBuf {
    current_tool_execution_context()
        .and_then(|ctx| ctx.workspace_override)
        .filter(|workspace| workspace.join(relative).exists())
        .unwrap_or_else(|| home.to_path_buf())
}

#[async_trait]
impl Tool for FileReadTool {
    fn name(&self) -> &str {
        "read"
    }

    fn concurrency_safe(&self) -> bool {
        true
    }

    fn description(&self) -> &str {
        "Read a text file with line numbers, 2000 lines at a time by default; a longer file \
         ends with the offset to continue from. Read a file before you edit or overwrite it. \
         Provide an absolute path, or a path relative to the rushdino home directory. \
         Example: {\"path\": \"/work/app/src/main.rs\", \"offset\": 2000}"
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Absolute path to any file on the filesystem, or a relative path \
                                    resolved from the rushdino home directory \
                                    (e.g. `documents/notes.txt`, `memory/daily/2026-03-21.md`)."
                },
                "offset": {
                    "type": "integer",
                    "description": "Line number to start reading from (0-indexed, default 0)",
                    "minimum": 0
                },
                "limit": {
                    "type": "integer",
                    "description": "Maximum number of lines to return (default 2000)",
                    "minimum": 1
                }
            },
            "required": ["path"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let path_str = args
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("path is required".to_owned()))?;

        let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;

        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .map(|v| v as usize)
            .unwrap_or(DEFAULT_LIMIT);

        let path = Path::new(path_str);

        // INTENTIONAL: Absolute paths bypass all root validation by design.
        // The agent is trusted — the operator controls which agents run and what
        // they can access. This is not exposed to untrusted external input.
        if path.is_absolute() {
            if file_edit_ops::is_read_denied(path, &self.home_dir) {
                return Err(AppError::Validation(
                    "Access denied: this file contains private credentials or protected runtime state. \
                     Credentials are entered in Settings → API Keys."
                        .to_owned(),
                ));
            }
            let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
            self.read(&resolved, offset, limit).await
        } else {
            let root = read_root(&self.home_dir, path_str);
            let target = root.join(path_str);
            let canonical = validate_path(&target, std::slice::from_ref(&root))
                .map_err(|e| AppError::Validation(format!("invalid path: {e}")))?;
            if file_edit_ops::is_read_denied(&canonical, &self.home_dir) {
                return Err(AppError::Validation(
                    "Access denied: this file contains private credentials or protected runtime state. \
                     Credentials are entered in Settings → API Keys."
                        .to_owned(),
                ));
            }
            self.read(&canonical, offset, limit).await
        }
    }
}

#[cfg(test)]
#[path = "file_read_tests.rs"]
mod tests;
