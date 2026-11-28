//! Operational tool for the Office Space (`builtin:office`).

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};
use sqlx::SqlitePool;

use rushdino_agent::{runtime_context::current_tool_execution_context, tool_registry::Tool};
use rushdino_common::{AppError, Result};

use super::{opt_str, required_str, to_pretty_json};
use crate::spaces::office::{self as office_pages, NewPage, PagePatch, Section, Writer};

pub struct OfficeSpaceTool {
    pool: Arc<SqlitePool>,
}

impl OfficeSpaceTool {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl Tool for OfficeSpaceTool {
    fn name(&self) -> &str {
        "office_space"
    }

    fn description(&self) -> &str {
        "Read, create, and update Office Space pages."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["list_pages", "get_page", "create_page", "update_page"],
                    "description": "Office Space operation to run"
                },
                "id": { "type": "string", "description": "Office page identifier" },
                "title": { "type": "string", "description": "Office page title" },
                "section": { "type": "string", "enum": ["team", "private"], "description": "Office page section" },
                "parent_id": { "type": "string", "description": "Office parent page id" },
                "markdown": { "type": "string", "description": "Office page body markdown" },
                "properties": { "type": "object", "description": "Office page properties" },
                "blocks": { "type": "array", "description": "Office page structured blocks" }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let action = required_str(&args, "action")?;
        let actor_id = current_tool_execution_context()
            .map(|ctx| ctx.actor_id)
            .filter(|id| !id.trim().is_empty())
            .unwrap_or_else(|| "main".to_owned());
        let writer = Writer::Bot(&actor_id);

        let out = match action.as_str() {
            "list_pages" => {
                let items = office_pages::list(self.pool.as_ref()).await?;
                json!({ "items": items })
            }
            "get_page" => {
                let id = required_str(&args, "id")?;
                json!(office_pages::get(self.pool.as_ref(), &id).await?)
            }
            "create_page" => {
                let section = args
                    .get("section")
                    .and_then(Value::as_str)
                    .map(|raw| match raw {
                        "private" => Ok(Section::Private),
                        "team" => Ok(Section::Team),
                        other => Err(AppError::Validation(format!(
                            "unknown office section: {other}"
                        ))),
                    })
                    .transpose()?;
                let page = office_pages::create(
                    self.pool.as_ref(),
                    NewPage {
                        title: opt_str(&args, "title").unwrap_or_default(),
                        section,
                        parent_id: opt_str(&args, "parent_id"),
                        markdown: opt_str(&args, "markdown"),
                    },
                    writer,
                )
                .await?;
                json!(page)
            }
            "update_page" => {
                let id = required_str(&args, "id")?;
                let page = office_pages::update(
                    self.pool.as_ref(),
                    &id,
                    PagePatch {
                        title: opt_str(&args, "title"),
                        properties: args.get("properties").filter(|v| !v.is_null()).cloned(),
                        blocks: args.get("blocks").filter(|v| !v.is_null()).cloned(),
                        markdown: opt_str(&args, "markdown"),
                        trashed: None,
                    },
                    writer,
                )
                .await?;
                json!(page)
            }
            other => {
                return Err(AppError::Validation(format!(
                    "unknown office action: {other}"
                )));
            }
        };
        to_pretty_json(&out)
    }
}

#[cfg(test)]
#[path = "office_tests.rs"]
mod tests;
