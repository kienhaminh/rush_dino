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

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::SKILL_LOAD;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Skills).with_concurrency_safe(true)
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
