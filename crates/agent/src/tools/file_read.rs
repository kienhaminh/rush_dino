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
    tools::bash::current_tool_execution_context,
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
mod tests {
    use std::{fs, io::Write};

    use tempfile::NamedTempFile;

    use serde_json::json;

    use super::*;

    fn make_tool(home_dir: PathBuf) -> FileReadTool {
        FileReadTool::new(home_dir, Arc::default())
    }

    #[tokio::test]
    async fn sensitive_files_are_denied_for_absolute_and_relative_paths() {
        let home_dir = tempfile::tempdir().unwrap();
        // Create the file so the path exists (denial should happen before open).
        let creds_path = home_dir.path().join("credentials.toml");
        fs::write(&creds_path, "anthropic_api_key = \"sk-secret\"").unwrap();

        let tool = make_tool(home_dir.path().to_path_buf());
        let result = tool
            .execute(json!({"path": creds_path.to_str().unwrap()}))
            .await;

        assert!(result.is_err(), "credentials.toml must be denied");
        assert!(result.unwrap_err().to_string().contains("Access denied"));

        let home_dir = tempfile::tempdir().unwrap();
        fs::write(home_dir.path().join("credentials.toml"), "secret = \"x\"").unwrap();

        let tool = make_tool(home_dir.path().to_path_buf());
        let result = tool.execute(json!({"path": "credentials.toml"})).await;

        assert!(
            result.is_err(),
            "credentials.toml must be denied via relative path"
        );
        assert!(result.unwrap_err().to_string().contains("Access denied"));

        let home_dir = tempfile::tempdir().unwrap();
        let env_path = home_dir.path().join(".env");
        fs::write(&env_path, "SECRET=value").unwrap();

        let tool = make_tool(home_dir.path().to_path_buf());
        let result = tool
            .execute(json!({"path": env_path.to_str().unwrap()}))
            .await;

        assert!(result.is_err(), ".env must be denied");
        assert!(result.unwrap_err().to_string().contains("Access denied"));
    }

    #[tokio::test]
    async fn relative_traversal_is_rejected() {
        let home = tempfile::tempdir().unwrap();
        let tool = FileReadTool::new(home.path().to_path_buf(), Arc::default());

        let result = tool
            .execute(serde_json::json!({ "path": "../../../etc/passwd" }))
            .await;
        assert!(result.is_err(), "path traversal should be rejected");
    }

    #[tokio::test]
    async fn offset_and_limit_plans() {
        let mut tmp = NamedTempFile::new().expect("create temp file");
        write!(tmp, "a\nb\nc\nd\ne").unwrap();

        let home_dir = tempfile::tempdir().unwrap();
        let tool = make_tool(home_dir.path().to_path_buf());
        let abs_path = tmp.path().to_str().unwrap().to_owned();

        let result = tool
            .execute(json!({"path": abs_path, "offset": 1, "limit": 2}))
            .await
            .unwrap();

        assert!(result.contains("2\tb"));
        assert!(result.contains("3\tc"));
        assert!(!result.contains("1\ta"));
        assert!(!result.contains("4\td"));
        assert!(result.contains("[lines 2-3 of 5 total; continue with offset 3]"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn symlink_to_credentials_toml_is_denied() {
        let home_dir = tempfile::tempdir().unwrap();
        let creds = home_dir.path().join("credentials.toml");
        fs::write(&creds, "api_key = 'secret'").unwrap();
        let workspace = home_dir.path().join("workspace");
        fs::create_dir_all(&workspace).unwrap();
        let link = workspace.join("innocent.txt");
        std::os::unix::fs::symlink(&creds, &link).unwrap();

        let tool = make_tool(home_dir.path().to_path_buf());
        let result = tool.execute(json!({"path": "workspace/innocent.txt"})).await;
        assert!(
            result.is_err(),
            "symlink to credentials.toml must be denied"
        );
        assert!(result.unwrap_err().to_string().contains("Access denied"));
    }
}
