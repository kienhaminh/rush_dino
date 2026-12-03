//! In-process discovery tool reporting installed Spaces and their enabled state.

use std::sync::Arc;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_agent::{ToolCategory, ToolContext, ToolMetadata, TypedTool};
use rushdino_common::Result;

use crate::spaces::SpaceHost;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListSpacesArgs {}

pub struct ListSpacesTool {
    spaces: Option<Arc<SpaceHost>>,
}

impl ListSpacesTool {
    pub fn new(spaces: Option<Arc<SpaceHost>>) -> Self {
        Self { spaces }
    }
}

#[async_trait]
impl TypedTool for ListSpacesTool {
    type Args = ListSpacesArgs;
    type Output = Value;

    fn name(&self) -> &str {
        "list_spaces"
    }

    fn description(&self) -> &str {
        "List installed Spaces with their enabled status, screens, and any activation errors."
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::server_core("list_spaces", ToolCategory::Registered)
            .with_concurrency_safe(true)
    }

    async fn call(&self, _ctx: &ToolContext, _args: Self::Args) -> Result<Self::Output> {
        Ok(match &self.spaces {
            Some(spaces) => json!({ "items": spaces.status().await? }),
            None => json!({ "items": [] }),
        })
    }
}

#[cfg(test)]
#[path = "spaces_tests.rs"]
mod tests;
