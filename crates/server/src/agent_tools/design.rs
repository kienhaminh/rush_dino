//! Operational tool for the Design Space (`builtin:design`).

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_agent::{ToolContext, ToolMetadata, TypedTool};
use rushdino_common::Result;

use super::require_non_empty;
use crate::spaces::design::DesignStore;

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DesignAction {
    ListFiles,
    GetFile,
    GetFrame,
}

#[derive(Deserialize, JsonSchema)]
pub struct DesignSpaceArgs {
    /// Design Space operation to run
    pub action: DesignAction,
    /// Design file identifier
    pub id: Option<String>,
    /// Design frame relative path
    pub path: Option<String>,
}

pub struct DesignSpaceTool {
    store: DesignStore,
}

impl DesignSpaceTool {
    pub(crate) fn new(store: DesignStore) -> Self {
        Self { store }
    }
}

#[async_trait]
impl TypedTool for DesignSpaceTool {
    type Args = DesignSpaceArgs;
    type Output = Value;

    fn name(&self) -> &str {
        "design_space"
    }

    fn description(&self) -> &str {
        "List Design Space files, inspect pages/frames, and read frame contents."
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::space("design", "design_space").with_concurrency_safe(true)
    }

    async fn call(&self, _ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        match args.action {
            DesignAction::ListFiles => {
                let items = self.store.list_files().await?;
                Ok(json!({ "items": items }))
            }
            DesignAction::GetFile => {
                let id = require_non_empty(args.id, "id")?;
                self.store.get_file(&id).await
            }
            DesignAction::GetFrame => {
                let id = require_non_empty(args.id, "id")?;
                let path = require_non_empty(args.path, "path")?;
                self.store.get_frame(&id, &path).await
            }
        }
    }
}

#[cfg(test)]
#[path = "design_tests.rs"]
mod tests;
