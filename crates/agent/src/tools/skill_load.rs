use std::sync::Arc;

use async_trait::async_trait;
use rushdino_common::Result;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use crate::{
    skill_manager::SkillManager,
    tool_contract::{ToolAvailability, ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SkillLoadArgs {
    /// Installed skill name, such as `code-review`.
    pub name: String,
}

pub struct SkillLoadTool {
    skills: Arc<SkillManager>,
}

impl SkillLoadTool {
    pub fn new(skills: Arc<SkillManager>) -> Self {
        Self { skills }
    }
}

#[async_trait]
impl TypedTool for SkillLoadTool {
    type Args = SkillLoadArgs;
    type Output = String;

    fn name(&self) -> &str {
        "skill_load"
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(
            "skill_load",
            ToolCategory::Skills,
            ToolAvailability::BaseBot,
        )
        .with_concurrency_safe(true)
    }

    fn description(&self) -> &str {
        "Load the current instructions for an installed skill. Returns the skill name, description, instructions, exact file hash, and absolute SKILL.md path; use that path with read for referenced resources."
    }

    async fn call(&self, _ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        Ok(json!(self.skills.snapshot(&args.name)?).to_string())
    }
}
