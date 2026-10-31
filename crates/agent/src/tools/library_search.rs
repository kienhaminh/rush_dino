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
         acting on a request so no Spec, Decision or note is missed. A Library belongs to one \
         Project; there is no global Library. In Main it searches every Project, and each hit \
         names its Project: never apply one Project's document to another."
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
        crate::audience::guard("library_search")?;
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
        // Each hit is labelled with its Project, as Memory and history results are (ADR 0049).
        let mut names = std::collections::HashMap::new();
        let mut labelled = Vec::with_capacity(hits.len());
        for hit in hits {
            if !names.contains_key(&hit.project_id) {
                let name = self.library.project_name(&hit.project_id).await?;
                names.insert(hit.project_id.clone(), name);
            }
            let mut value =
                serde_json::to_value(&hit).map_err(|e| AppError::Agent(e.to_string()))?;
            value["layer"] = json!("project");
            value["projectName"] = json!(names.get(&hit.project_id).cloned().flatten());
            labelled.push(value);
        }
        let searched = match &scope {
            project_scope::ProjectScope::Project(id) => json!({
                "projectId": id,
                "projectName": self.library.project_name(id).await?,
            }),
            project_scope::ProjectScope::Main => json!("every Project"),
        };
        Ok(json!({ "searched": searched, "hits": labelled }).to_string())
    }
}
