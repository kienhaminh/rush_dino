use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;

use rushdino_common::{AppError, Result};
use rushdino_security::validation::validate_path;

use crate::{
    file_edit_ops,
    file_state::{session_key, FileStateStore},
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

/// Default maximum number of lines returned per read.
const DEFAULT_LIMIT: u64 = 2000;

#[derive(Deserialize, JsonSchema)]
pub struct FileReadArgs {
    /// Server by default. On client the operator chooses the file to share.
    #[serde(default)]
    pub target: super::computer::ComputerTarget,
    /// Absolute path to any file on the filesystem, or a relative path resolved from the rushdino home directory
    /// (e.g. `documents/notes.txt`, `memory/daily/2026-03-21.md`).
    pub path: String,
    /// Line number to start reading from (0-indexed, default 0)
    pub offset: Option<u64>,
    /// Maximum number of lines to return (default 2000)
    #[schemars(range(min = 1))]
    pub limit: Option<u64>,
}

pub struct FileReadTool {
    operator: Option<crate::system_broker::SharedUserInputBroker>,
    /// Home directory (~/.rushdino). Relative paths are resolved here so that
    /// sub-paths like `memory/daily/YYYY-MM-DD.md` or `documents/foo.txt` work
    /// without requiring the caller to supply an absolute path.
    home_dir: PathBuf,
    states: Arc<FileStateStore>,
}

impl FileReadTool {
    pub fn new(home_dir: PathBuf, states: Arc<FileStateStore>) -> Self {
        Self {
            home_dir,
            states,
            operator: None,
        }
    }

    pub fn with_operator(mut self, broker: crate::system_broker::SharedUserInputBroker) -> Self {
        self.operator = Some(broker);
        self
    }

    async fn read(
        &self,
        ctx: &ToolContext,
        path: &Path,
        offset: usize,
        limit: usize,
    ) -> Result<String> {
        let session = session_key(Some(ctx));
        file_edit_ops::read_file(&self.states, &session, path, offset, limit).await
    }
}

/// The root a relative `read` path resolves from: where `edit` and `write` start (the agent's
/// workspace, or the home's `work` folder without one) when the file exists there, so it reads
/// what they would change, else the home, so memory and Documents paths do not shift with it.
pub(crate) fn read_root(ctx: &ToolContext, home: &Path, relative: &str) -> PathBuf {
    let start = ctx
        .workspace_override
        .clone()
        .unwrap_or_else(|| home.join(rushdino_common::init::WORK_DIR));
    if start.join(relative).exists() {
        start
    } else {
        home.to_path_buf()
    }
}

#[async_trait]
impl TypedTool for FileReadTool {
    type Args = FileReadArgs;
    type Output = String;

    fn name(&self) -> &str {
        "read"
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin("read", ToolCategory::Files).with_concurrency_safe(true)
    }

    fn description(&self) -> &str {
        "Read numbered lines on the server. Relative paths start in the workspace, then the runtime home. \
         In direct desktop chat, target=client asks the operator to choose and share a text file."
    }

    fn concurrency_safe_for_args(&self, args: &serde_json::Value) -> bool {
        !super::computer::is_client(args)
    }

    fn returns_outside_content(&self, args: &serde_json::Value) -> bool {
        super::computer::is_client(args)
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let offset = args.offset.unwrap_or(0);
        let limit = args.limit.unwrap_or(DEFAULT_LIMIT);
        if args.target == super::computer::ComputerTarget::Client {
            return super::computer::client_read(
                self.operator.as_ref(),
                ctx,
                args.path,
                offset,
                limit,
            )
            .await;
        }
        let (offset, limit) = (offset as usize, limit as usize);
        let path = Path::new(&args.path);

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
            self.read(ctx, &resolved, offset, limit).await
        } else {
            let root = read_root(ctx, &self.home_dir, &args.path);
            let target = root.join(&args.path);
            let canonical = validate_path(&target, std::slice::from_ref(&root))
                .map_err(|e| AppError::Validation(format!("invalid path: {e}")))?;
            if file_edit_ops::is_read_denied(&canonical, &self.home_dir) {
                return Err(AppError::Validation(
                    "Access denied: this file contains private credentials or protected runtime state. \
                     Credentials are entered in Settings → API Keys."
                        .to_owned(),
                ));
            }
            self.read(ctx, &canonical, offset, limit).await
        }
    }
}

#[cfg(test)]
#[path = "file_read_tests.rs"]
mod tests;
