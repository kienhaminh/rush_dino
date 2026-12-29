use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;

use rushdino_common::{AppError, Result};
use rushdino_security::validation::validate_path;

use super::file_mutation::{expand_user_path, FileMutation};
use crate::{
    file_edit_ops::{self, Edit},
    file_state::session_key,
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Deserialize, JsonSchema)]
pub struct EditSpecArg {
    #[serde(alias = "oldText")]
    pub old_text: String,
    #[serde(alias = "newText")]
    pub new_text: String,
    #[serde(default, alias = "replaceAll")]
    pub replace_all: bool,
}

#[derive(Deserialize, JsonSchema)]
pub struct FileEditArgs {
    pub path: String,
    pub edits: Option<Vec<EditSpecArg>>,
    #[serde(alias = "oldText")]
    pub old_text: Option<String>,
    #[serde(alias = "newText")]
    pub new_text: Option<String>,
    #[serde(alias = "replaceAll")]
    pub replace_all: Option<bool>,
    #[serde(default, alias = "expectedRevision")]
    pub expected_revision: Option<String>,
}

pub type FileEditTool = FileMutation<FileEditArgs>;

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

        if let Some(warning) = self
            .before_write(ctx, &target, &effective_workspace)
            .await?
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

#[cfg(test)]
#[path = "file_edit_tests.rs"]
mod tests;
