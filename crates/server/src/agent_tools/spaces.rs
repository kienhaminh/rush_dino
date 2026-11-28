//! In-process discovery tool reporting installed Spaces and their enabled state.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_agent::tool_registry::Tool;
use rushdino_common::Result;

use super::to_pretty_json;
use crate::spaces::SpaceHost;

pub struct ListSpacesTool {
    spaces: Option<Arc<SpaceHost>>,
}

impl ListSpacesTool {
    pub fn new(spaces: Option<Arc<SpaceHost>>) -> Self {
        Self { spaces }
    }
}

#[async_trait]
impl Tool for ListSpacesTool {
    fn name(&self) -> &str {
        "list_spaces"
    }

    fn concurrency_safe(&self) -> bool {
        true
    }

    fn description(&self) -> &str {
        "List installed Spaces with their enabled status, screens, and any activation errors."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        })
    }

    async fn execute(&self, _args: Value) -> Result<String> {
        let out = match &self.spaces {
            Some(spaces) => json!({ "items": spaces.status().await? }),
            None => json!({ "items": [] }),
        };
        to_pretty_json(&out)
    }
}

#[cfg(test)]
#[path = "spaces_tests.rs"]
mod tests;
