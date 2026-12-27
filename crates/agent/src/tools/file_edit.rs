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
    /// File to edit, inside the server workspace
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
    /// Optional revision token returned by `read` when editing a local client file
    #[serde(default, alias = "expectedRevision")]
    pub expected_revision: Option<String>,
}

pub struct FileEditTool {
    /// The workspace root. All edits are restricted to this directory unless `allow_absolute_paths` is enabled.
    workspace: PathBuf,
    states: Arc<FileStateStore>,
    /// Set in the app so pre-write checks warn when another bot is actively editing the same area.
    pool: Option<Arc<sqlx::SqlitePool>>,
    activity: Option<Arc<crate::tool_activity::ToolActivityLog>>,
    /// Relative paths of a bot without a workspace of its own start in the `work` folder.
    start_in_work: bool,
    /// Allow editing absolute / `~/` paths on the host when not workspace-fenced.
    allow_absolute_paths: bool,
}

impl FileEditTool {
    pub fn new(workspace: PathBuf, states: Arc<FileStateStore>) -> Self {
        Self {
            workspace,
            states,
            pool: None,
            activity: None,
            start_in_work: false,
            allow_absolute_paths: false,
        }
    }

    /// Resolves relative paths from the workspace's `work` folder when the turn has no
    /// workspace of its own (`rushdino_common::init::WORK_DIR`).
    pub fn starting_in_work(mut self) -> Self {
        self.start_in_work = true;
        self
    }

    /// Allows editing absolute / `~/` paths on the local host when the turn is not fenced.
    pub fn allowing_absolute_paths(mut self) -> Self {
        self.allow_absolute_paths = true;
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

    pub fn with_activity(mut self, activity: Arc<crate::tool_activity::ToolActivityLog>) -> Self {
        self.activity = Some(activity);
        self
    }

    async fn check_pre_write_area(
        &self,
        ctx: &ToolContext,
        target: &std::path::Path,
        workspace_root: &std::path::Path,
    ) -> Option<String> {
        let activity = self.activity.as_deref()?;
        let run_key = ctx
            .run_id
            .as_deref()
            .or(ctx.conversation_id.as_deref())
            .unwrap_or("default");
        let conflict = activity.check_pre_write_conflict(
            run_key,
            ctx.actor_or_main(),
            target,
            workspace_root,
        )?;
        let slug = crate::team::live_state::bot_slug(self.pool.as_deref(), &conflict.bot_id).await;
        let scope = if conflict.same_file {
            "same file"
        } else {
            "same directory"
        };
        Some(format!(
            "Heads-up (not written yet): @{slug} is actively working on {} ({}, {scope}). \
             Coordinate via `message_bot` or `group_chat` to avoid overlap, or re-run this call \
             if you've already agreed to proceed.",
            conflict.path, conflict.tool
        ))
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

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::EDIT;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Files)
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let edits = resolve_edits(args.edits, args.old_text, args.new_text, args.replace_all)?;

        let (base, effective_workspace) = self.base_and_root(ctx);
        let expanded = expand_user_path(&args.path);
        let raw_path = std::path::Path::new(&expanded);

        let fenced = ctx.is_workspace_fenced();
        let target = if self.allow_absolute_paths && !fenced && raw_path.is_absolute() {
            let resolved = raw_path
                .canonicalize()
                .map_err(|e| AppError::Validation(format!("invalid path: {e}")))?;
            file_edit_ops::check_unrestricted_write_allowed(&resolved, &self.workspace)?;
            resolved
        } else {
            let raw = if raw_path.is_absolute() {
                raw_path.to_path_buf()
            } else {
                base.join(&args.path)
            };
            let target = validate_path(&raw, std::slice::from_ref(&effective_workspace))
                .map_err(|e| AppError::Validation(format!("invalid path: {e}")))?;
            file_edit_ops::protect_runtime_config(&target, &self.workspace)?;
            target
        };

        if let Some(folder) = target.parent() {
            crate::checkpoint::before_tool_change(ctx, folder).await;
        }
        // Check again at write time, after any approval or checkpoint wait.
        if fenced {
            crate::space_binding::ensure_live(ctx.mission_id.as_deref())?;
            crate::space_binding::check_write(&effective_workspace, &target)?;
        }
        if let Some(warning) = self
            .check_pre_write_area(ctx, &target, &effective_workspace)
            .await
        {
            return Ok(warning);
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
        Ok(out)
    }
}

fn expand_user_path(raw: &str) -> String {
    if raw == "~" || raw.starts_with("~/") {
        if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            let home_path = PathBuf::from(home);
            if raw == "~" {
                return home_path.to_string_lossy().into_owned();
            }
            return home_path
                .join(raw.trim_start_matches("~/"))
                .to_string_lossy()
                .into_owned();
        }
    }
    raw.to_owned()
}

#[cfg(test)]
#[path = "file_edit_tests.rs"]
mod tests;
