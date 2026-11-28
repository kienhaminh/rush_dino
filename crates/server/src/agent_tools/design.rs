//! Operational tool for the Design Space (`builtin:design`).

use std::{path::PathBuf, sync::Arc};

use async_trait::async_trait;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use rushdino_agent::tool_registry::Tool;
use rushdino_common::{AppError, Result};

use super::{required_str, to_pretty_json};
use crate::design_space_domain::{get_file_detail, get_frame_detail, list_files_rows};

pub struct DesignSpaceTool {
    pool: Arc<SqlitePool>,
    data_dir: PathBuf,
}

impl DesignSpaceTool {
    pub fn new(pool: Arc<SqlitePool>, data_dir: PathBuf) -> Self {
        Self { pool, data_dir }
    }
}

#[async_trait]
impl Tool for DesignSpaceTool {
    fn name(&self) -> &str {
        "design_space"
    }

    fn concurrency_safe(&self) -> bool {
        true
    }

    fn description(&self) -> &str {
        "List Design Space files, inspect pages/frames, and read frame contents."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["list_files", "get_file", "get_frame"],
                    "description": "Design Space operation to run"
                },
                "id": { "type": "string", "description": "Design file identifier" },
                "path": { "type": "string", "description": "Design frame relative path" }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let action = required_str(&args, "action")?;
        let out = match action.as_str() {
            "list_files" => {
                let items = list_files_rows(self.pool.as_ref()).await?;
                json!({ "items": items })
            }
            "get_file" => {
                let id = required_str(&args, "id")?;
                get_file_detail(self.pool.as_ref(), &self.data_dir, &id).await?
            }
            "get_frame" => {
                let id = required_str(&args, "id")?;
                let path = required_str(&args, "path")?;
                get_frame_detail(self.pool.as_ref(), &self.data_dir, &id, &path).await?
            }
            other => {
                return Err(AppError::Validation(format!(
                    "unknown design action: {other}"
                )));
            }
        };
        to_pretty_json(&out)
    }
}

#[cfg(test)]
#[path = "design_tests.rs"]
mod tests;
