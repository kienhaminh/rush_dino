use std::sync::Arc;

use async_trait::async_trait;
use rushdino_common::{AppError, Result};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use crate::{
    skill_manager::SkillManager,
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SkillSearchArgs {
    /// Words describing the skill, such as `release notes` or `code review`.
    pub query: String,
    /// Maximum number of skills to return (1-10, default 5).
    #[serde(default, deserialize_with = "super::deserialize_present_u64")]
    #[schemars(range(min = 1, max = 10))]
    pub limit: Option<u64>,
}

pub struct SkillSearchTool {
    skills: Arc<SkillManager>,
}

impl SkillSearchTool {
    pub fn new(skills: Arc<SkillManager>) -> Self {
        Self { skills }
    }
}

#[async_trait]
impl TypedTool for SkillSearchTool {
    type Args = SkillSearchArgs;
    type Output = String;

    fn name(&self) -> &str {
        "skill_search"
    }

    fn prompt_guide(&self) -> Option<&str> {
        Some("Search installed skills live with `skill_search` and load with `skill_load` before following one.")
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin("skill_search", ToolCategory::Skills).with_concurrency_safe(true)
    }

    fn description(&self) -> &str {
        "Search currently installed, enabled skills by name and description. Returns only names and descriptions; use skill_load to read a skill's instructions."
    }

    async fn call(&self, _ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let limit = match args.limit {
            None => 5,
            Some(limit) if (1..=10).contains(&limit) => limit as usize,
            Some(_) => {
                return Err(AppError::Validation(
                    "limit must be an integer from 1 to 10".to_owned(),
                ));
            }
        };
        let skills = self.skills.search(&args.query, limit)?;
        Ok(json!({"skills": skills}).to_string())
    }
}

#[cfg(test)]
#[path = "skill_search_tests.rs"]
mod tests;
