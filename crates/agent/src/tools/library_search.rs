use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use crate::{library::Library, project_scope, tool_registry::Tool};

pub struct LibrarySearchTool {
    library: Arc<Library>,
}

impl LibrarySearchTool {
    pub fn new(library: Arc<Library>) -> Self {
        Self { library }
    }
}

#[async_trait]
impl Tool for LibrarySearchTool {
    fn name(&self) -> &str {
        "library_search"
    }

    fn concurrency_safe(&self) -> bool {
        true
    }

    fn description(&self) -> &str {
        "Full-text search of the current Project's Library: its managed folder and the text \
         files of its linked folders, always up to date with disk. Returns absolute paths and \
         snippets; open a hit with `read`. A hit with `outdated` was contradicted by newer \
         work, and `repairedLinks` names the document each broken link means. Search before \
         acting on a request so no Spec, Decision or note is missed. In Main it searches every \
         Project."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": {"type": "string", "description": "Words to look for; any of them may match."},
                "limit": {"type": "integer", "minimum": 1, "maximum": 50}
            },
            "required": ["query"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let query = args
            .get("query")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("query is required".to_owned()))?;
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .map_or(10, |n| n.clamp(1, 50) as usize);
        let scope = project_scope::current().ok_or_else(|| {
            AppError::Validation("library_search is only available in a Project or Main".into())
        })?;
        let hits = self.library.search(&scope, query, limit).await?;
        Ok(json!({ "hits": hits }).to_string())
    }
}
