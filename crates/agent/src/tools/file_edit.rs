use std::{path::PathBuf, sync::Arc};

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;

use rushdino_common::{AppError, Result};
use rushdino_security::validation::validate_path;

use crate::{
    file_edit_ops::{self, Edit},
    file_state::{session_key, FileStateStore},
    system_broker::{ClientEditSpec, ClientFsOp, SharedClientFsBroker},
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Deserialize, JsonSchema)]
pub struct EditSpecArg {
    /// Exact text to replace, including whitespace
    #[serde(alias = "oldText")]
    pub old_text: String,
    /// Replacement text
    #[serde(alias = "newText")]
    pub new_text: String,
    /// Replace every match instead of requiring exactly one (default false)
    #[serde(default, alias = "replaceAll")]
    pub replace_all: bool,
}

#[derive(Deserialize, JsonSchema)]
pub struct FileEditArgs {
    /// Server by default. With target=client, edits directly on the connected desktop computer.
    #[serde(default)]
    pub target: super::computer::ComputerTarget,
    /// File to edit, inside the server workspace, or an absolute or ~/ path for client
    pub path: String,
    /// Revision from a direct client read. Required for client edits and overwrites. Omit for creation.
    pub expected_revision: Option<String>,
    /// Replacements applied in order; if one fails none is written
    pub edits: Option<Vec<EditSpecArg>>,
    /// Single-edit form: exact text to replace (use `edits` for several)
    #[serde(alias = "oldText")]
    pub old_text: Option<String>,
    /// Single-edit form: replacement text
    #[serde(alias = "newText")]
    pub new_text: Option<String>,
    /// Single-edit form: replace every match
    #[serde(alias = "replaceAll")]
    pub replace_all: Option<bool>,
}

pub struct FileEditTool {
    /// The workspace root. All edits are restricted to this directory.
    workspace: PathBuf,
    states: Arc<FileStateStore>,
    /// Set in the app so a write in another bot's work area carries a heads-up.
    pool: Option<Arc<sqlx::SqlitePool>>,
    /// Relative paths of a bot without a workspace of its own start in the `work` folder.
    start_in_work: bool,
    client_fs: Option<SharedClientFsBroker>,
}

impl FileEditTool {
    pub fn new(workspace: PathBuf, states: Arc<FileStateStore>) -> Self {
        Self {
            workspace,
            states,
            pool: None,
            start_in_work: false,
            client_fs: None,
        }
    }

    pub fn with_client_fs(mut self, broker: SharedClientFsBroker) -> Self {
        self.client_fs = Some(broker);
        self
    }

    /// Resolves relative paths from the workspace's `work` folder when the turn has no
    /// workspace of its own (`rushdino_common::init::WORK_DIR`).
    pub fn starting_in_work(mut self) -> Self {
        self.start_in_work = true;
        self
    }

    /// Where relative paths start and the root they must stay under.
    fn base_and_root(&self, ctx: &ToolContext) -> (PathBuf, PathBuf) {
        match &ctx.workspace_override {
            Some(workspace) => (workspace.clone(), workspace.clone()),
            None if self.start_in_work => (
                rushdino_common::init::work_dir(&self.workspace),
                self.workspace.clone(),
            ),
            None => (self.workspace.clone(), self.workspace.clone()),
        }
    }

    pub fn with_pool(mut self, pool: Arc<sqlx::SqlitePool>) -> Self {
        self.pool = Some(pool);
        self
    }

    async fn with_area_warning(
        &self,
        ctx: &ToolContext,
        target: &std::path::Path,
        out: String,
    ) -> String {
        let Some(pool) = self.pool.clone() else {
            return out;
        };
        match crate::team_board::area_warning(
            pool,
            ctx.actor_or_main(),
            &target.display().to_string(),
        )
        .await
        {
            Some(warning) => format!("{out}\n\n{warning}"),
            None => out,
        }
    }
}

/// Resolves the `edits` list or single top-level `old_text`/`new_text` shape.
fn resolve_edits(
    edits: Option<Vec<EditSpecArg>>,
    old_text: Option<String>,
    new_text: Option<String>,
    replace_all: Option<bool>,
) -> Result<Vec<Edit>> {
    match edits {
        Some(list) => {
            if old_text.is_some() || new_text.is_some() {
                return Err(AppError::Validation(
                    "pass either edits or old_text/new_text, not both".to_owned(),
                ));
            }
            Ok(list
                .into_iter()
                .map(|item| Edit {
                    old_text: item.old_text,
                    new_text: item.new_text,
                    replace_all: item.replace_all,
                })
                .collect())
        }
        None => Ok(vec![Edit {
            old_text: old_text
                .ok_or_else(|| AppError::Validation("old_text is required".to_owned()))?,
            new_text: new_text
                .ok_or_else(|| AppError::Validation("new_text is required".to_owned()))?,
            replace_all: replace_all.unwrap_or(false),
        }]),
    }
}

#[async_trait]
impl TypedTool for FileEditTool {
    type Args = FileEditArgs;
    type Output = String;

    fn name(&self) -> &str {
        "edit"
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin("edit", ToolCategory::Files)
    }

    fn description(&self) -> &str {
        "With target=client use an absolute or ~/ desktop path. Client changes return no diff. \
         On the server, replace exact text in a text file you have read. `edits` apply in order, all or \
         nothing; each old_text must match the file exactly once (add surrounding lines to make \
         it unique) unless replace_all. Line endings are kept. Returns a unified diff. If the \
         file changed since your last read, read it again. Paths are relative to the workspace \
         or absolute under it. Example: {\"path\": \"src/lib.rs\", \"edits\": [{\"old_text\": \
         \"let retries = 3;\", \"new_text\": \"let retries = 5;\"}]}"
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let edits = resolve_edits(args.edits, args.old_text, args.new_text, args.replace_all)?;

        if args.target == super::computer::ComputerTarget::Client {
            super::computer::ensure_client_fs_allowed(ctx)?;
            let broker = self.client_fs.as_ref().ok_or_else(|| {
                AppError::Agent(
                    "No desktop client is connected to serve local files. Open the RushDino desktop app to access local paths."
                        .to_owned(),
                )
            })?;
            let expected_revision = args
                .expected_revision
                .filter(|r| !r.trim().is_empty())
                .ok_or_else(|| {
                    AppError::Validation(
                        "Read the client file first and supply expected_revision.".into(),
                    )
                })?;
            let client_edits = edits
                .into_iter()
                .map(|e| ClientEditSpec {
                    old_text: e.old_text,
                    new_text: e.new_text,
                    replace_all: e.replace_all,
                })
                .collect();
            let value = broker
                .client_fs_call(ClientFsOp::Edit {
                    path: args.path,
                    edits: client_edits,
                    expected_revision,
                })
                .await?;
            return value
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| AppError::Agent("Invalid desktop edit response".to_owned()));
        }

        let (base, effective_workspace) = self.base_and_root(ctx);

        let raw = if std::path::Path::new(&args.path).is_absolute() {
            PathBuf::from(&args.path)
        } else {
            base.join(&args.path)
        };

        let target = validate_path(&raw, std::slice::from_ref(&effective_workspace))
            .map_err(|e| AppError::Validation(format!("invalid path: {e}")))?;
        file_edit_ops::protect_runtime_config(&target, &self.workspace)?;

        if let Some(folder) = target.parent() {
            crate::checkpoint::before_tool_change(ctx, folder).await;
        }
        // Check again at write time, after any approval or checkpoint wait.
        if ctx.workspace_fenced {
            crate::mission_folders::ensure_live(ctx.mission_id.as_deref())?;
            crate::mission_folders::check_write(&effective_workspace, &target)?;
        }
        let changed = file_edit_ops::edit_file(
            &self.states,
            &session_key(Some(ctx)),
            &target,
            &args.path,
            &edits,
        )
        .await?;
        let count = edits.len();
        let out = format!(
            "Edited {} ({count} edit{}, {} replacement{}).\n{}",
            changed.path.display(),
            if count == 1 { "" } else { "s" },
            changed.replacements,
            if changed.replacements == 1 { "" } else { "s" },
            changed.diff
        );
        Ok(self.with_area_warning(ctx, &target, out).await)
    }
}

#[cfg(test)]
#[path = "file_edit_tests.rs"]
mod tests;
