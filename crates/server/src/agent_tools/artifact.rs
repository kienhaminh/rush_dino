//! A single create-only save. The linked Desktop owns every filesystem operation.

use async_trait::async_trait;
use rushdino_agent::{ToolCategory, ToolContext, ToolMetadata, TypedTool};
use rushdino_common::{AppError, Result};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use super::spaces::{attach_space_link, direct_save_run, reaches_spaces};
use crate::spaces::{kinds, local_jobs, SpaceStore};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArtifactArgs {
    /// New file relative to My Space, including its extension. Missing folders are created.
    path: String,
    /// Complete UTF-8 content. Use Markdown for .docx and CSV for .xlsx.
    content: String,
}

impl ArtifactArgs {
    fn validate(&self, task: bool) -> Result<()> {
        if self.content.len() > local_jobs::MAX_TEXT_BYTES
            || self.content.trim().is_empty()
            || self.content.contains('\0')
        {
            return Err(AppError::Validation(
                "Provide nonempty text of at most 1 MiB.".into(),
            ));
        }
        if !local_jobs::is_plain_path(&self.path)?
            || kinds::canvas_root(&self.path).is_some()
            || self
                .path
                .split('/')
                .any(|part| part.len() > 255 || part.to_ascii_lowercase().ends_with(".rdvideo"))
        {
            return Err(AppError::Validation(
                "Choose a relative file path in a regular My Space folder.".into(),
            ));
        }
        let ext = self
            .path
            .rsplit('/')
            .next()
            .and_then(|leaf| leaf.rsplit_once('.'))
            .map_or_else(String::new, |(_, ext)| ext.to_ascii_lowercase());
        if task && !rushdino_agent::tasks::valid_document(&self.path) {
            return Err(AppError::Validation(
                "A Board artifact requires a new .md file.".into(),
            ));
        }
        if !matches!(
            ext.as_str(),
            "md" | "markdown"
                | "txt"
                | "html"
                | "htm"
                | "csv"
                | "tsv"
                | "json"
                | "yaml"
                | "yml"
                | "xml"
                | "svg"
                | "css"
                | "js"
                | "ts"
                | "py"
                | "rs"
                | "sql"
                | "toml"
                | "docx"
                | "xlsx"
        ) {
            return Err(AppError::Validation(
                "Choose a text file such as .md, .html or .csv, or a .docx or .xlsx document."
                    .into(),
            ));
        }
        Ok(())
    }
}

pub struct ArtifactTool {
    store: SpaceStore,
}

impl ArtifactTool {
    pub(crate) fn new(store: SpaceStore) -> Self {
        Self { store }
    }
}

#[async_trait]
impl TypedTool for ArtifactTool {
    type Args = ArtifactArgs;
    type Output = Value;
    const SPEC: &'static rushdino_agent::tool_catalog::ToolSpec =
        &rushdino_agent::tool_catalog::ARTIFACT;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::server_core(Self::SPEC.name, ToolCategory::Registered)
    }

    fn offered(&self, ctx: &ToolContext) -> bool {
        reaches_spaces(ctx)
    }

    fn blocks_provisional_routine(&self, _: &Value) -> bool {
        true
    }

    async fn call(&self, ctx: &ToolContext, args: ArtifactArgs) -> Result<Value> {
        let space = self.store.space_for_turn(ctx, None).await?;
        let run = if ctx.is_task() {
            self.store.check_turn_may_read(ctx, &space).await?;
            Some(
                ctx.run_id
                    .clone()
                    .ok_or_else(|| AppError::Conflict("Missing task run".into()))?,
            )
        } else {
            self.store.check_turn_may_change(ctx, &space).await?;
            None
        };
        args.validate(ctx.is_task())?;
        let mut job = self
            .store
            .create_artifact(
                ctx,
                space.clone(),
                args.path,
                args.content,
                run,
                direct_save_run(ctx).map(str::to_owned),
            )
            .await?;
        if job["state"] != "completed" {
            return Ok(job);
        }
        attach_space_link(&space, &mut job, true);
        let mut receipt = json!({"state":"completed","path":job["result"],"link":job["link"]});
        if let Some(notes) = job.get("notes") {
            receipt["notes"] = notes.clone();
        }
        Ok(receipt)
    }
}

#[cfg(test)]
#[path = "artifact_tests.rs"]
mod tests;
