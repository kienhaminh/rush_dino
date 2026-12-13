use std::sync::Arc;

use async_trait::async_trait;
use rushdino_common::Result;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use crate::{
    skill_manager::SkillManager,
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SkillLoadArgs {
    /// Installed skill name, such as `code-review`.
    pub name: String,
}

pub struct SkillLoadTool {
    skills: Arc<SkillManager>,
    pool: Option<Arc<sqlx::SqlitePool>>,
}

impl SkillLoadTool {
    pub fn new(skills: Arc<SkillManager>) -> Self {
        Self { skills, pool: None }
    }

    pub fn with_pool(mut self, pool: Arc<sqlx::SqlitePool>) -> Self {
        self.pool = Some(pool);
        self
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
        ToolMetadata::builtin("skill_load", ToolCategory::Skills).with_concurrency_safe(true)
    }

    fn description(&self) -> &str {
        "Load the current instructions for an enabled skill by name, including a skill found with skill_search or assigned to a bot in team_tasks. Returns the name, description, instructions, exact file hash, and absolute SKILL.md path; use that path with read for referenced resources."
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let skill = self.skills.snapshot(&args.name)?;
        ctx.source_reads.record_skill(&skill.name, &skill.hash);
        if let Some(pool) = &self.pool {
            crate::dreaming::exposure::record(
                pool,
                ctx.actor_or_main(),
                "skill",
                &skill.name,
                &skill.hash,
            )
            .await;
        }
        Ok(json!(skill).to_string())
    }
}
