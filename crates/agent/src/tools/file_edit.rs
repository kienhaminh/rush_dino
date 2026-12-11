use std::{path::PathBuf, sync::Arc};

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;

use rushdino_common::{AppError, Result};
use rushdino_security::validation::validate_path;

use crate::{
    file_edit_ops::{self, Edit},
    file_state::{session_key, FileStateStore},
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
    /// File to edit, relative to the workspace or absolute under it
    pub path: String,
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
}

impl FileEditTool {
    pub fn new(workspace: PathBuf, states: Arc<FileStateStore>) -> Self {
        Self {
            workspace,
            states,
            pool: None,
            start_in_work: false,
        }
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
        "Replace exact text in a text file you have read. `edits` apply in order, all or \
         nothing; each old_text must match the file exactly once (add surrounding lines to make \
         it unique) unless replace_all. Line endings are kept. Returns a unified diff. If the \
         file changed since your last read, read it again. Paths are relative to the workspace \
         or absolute under it. Example: {\"path\": \"src/lib.rs\", \"edits\": [{\"old_text\": \
         \"let retries = 3;\", \"new_text\": \"let retries = 5;\"}]}"
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let edits = resolve_edits(args.edits, args.old_text, args.new_text, args.replace_all)?;

        let (base, effective_workspace) = self.base_and_root(ctx);

        let raw = if std::path::Path::new(&args.path).is_absolute() {
            PathBuf::from(&args.path)
        } else {
            base.join(&args.path)
        };

        let target = validate_path(&raw, std::slice::from_ref(&effective_workspace))
            .map_err(|e| AppError::Validation(format!("invalid path: {e}")))?;
        file_edit_ops::protect_runtime_config(&target, &self.workspace)?;

        // Checked last, after any approval wait, so the target is judged as it is when written.
        if ctx.workspace_fenced {
            crate::mission_folders::ensure_live(ctx.mission_id.as_deref())?;
            crate::mission_folders::check_write(&effective_workspace, &target)?;
        }
        if let Some(folder) = target.parent() {
            crate::checkpoint::before_tool_change(ctx, folder).await;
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
