//! Operational tool for the Office Space (`builtin:office`).

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use rushdino_agent::{ToolContext, ToolMetadata, TypedTool};
use rushdino_common::Result;

use super::require_non_empty;
use crate::spaces::office::{NewPage, OfficeStore, PagePatch, Section, Writer};

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OfficeAction {
    ListPages,
    GetPage,
    CreatePage,
    UpdatePage,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OfficeSectionArg {
    Team,
    Private,
}

impl From<OfficeSectionArg> for Section {
    fn from(section: OfficeSectionArg) -> Self {
        match section {
            OfficeSectionArg::Team => Self::Team,
            OfficeSectionArg::Private => Self::Private,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct OfficeSpaceArgs {
    /// Office Space operation to run
    pub action: OfficeAction,
    /// Office page identifier
    pub id: Option<String>,
    /// Office page title
    pub title: Option<String>,
    /// Office page section
    pub section: Option<OfficeSectionArg>,
    /// Office parent page id
    pub parent_id: Option<String>,
    /// Office page body markdown
    pub markdown: Option<String>,
    /// Office page properties
    pub properties: Option<Map<String, Value>>,
    /// Office page structured blocks
    pub blocks: Option<Vec<Value>>,
}

pub struct OfficeSpaceTool {
    store: OfficeStore,
}

impl OfficeSpaceTool {
    pub(crate) fn new(store: OfficeStore) -> Self {
        Self { store }
    }
}

#[async_trait]
impl TypedTool for OfficeSpaceTool {
    type Args = OfficeSpaceArgs;
    type Output = Value;

    fn name(&self) -> &str {
        "office_space"
    }

    fn description(&self) -> &str {
        "Read, create, and update Office Space pages."
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::space("office", "office_space")
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let writer = Writer::Bot(ctx.actor_or_main());
        match args.action {
            OfficeAction::ListPages => {
                let items = self.store.list().await?;
                Ok(json!({ "items": items }))
            }
            OfficeAction::GetPage => {
                let id = require_non_empty(args.id, "id")?;
                Ok(json!(self.store.get(&id).await?))
            }
            OfficeAction::CreatePage => {
                let page = self
                    .store
                    .create(
                        NewPage {
                            title: args.title.unwrap_or_default(),
                            section: args.section.map(Section::from),
                            parent_id: args.parent_id,
                            markdown: args.markdown,
                        },
                        writer,
                    )
                    .await?;
                Ok(json!(page))
            }
            OfficeAction::UpdatePage => {
                let id = require_non_empty(args.id, "id")?;
                let page = self
                    .store
                    .update(
                        &id,
                        PagePatch {
                            title: args.title,
                            properties: args.properties.map(Value::Object),
                            blocks: args.blocks.map(Value::Array),
                            markdown: args.markdown,
                            trashed: None,
                        },
                        writer,
                    )
                    .await?;
                Ok(json!(page))
            }
        }
    }
}

#[cfg(test)]
#[path = "office_tests.rs"]
mod tests;
