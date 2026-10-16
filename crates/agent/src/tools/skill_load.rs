use std::sync::Arc;

use async_trait::async_trait;
use rushdino_common::{AppError, Result};
use serde_json::{json, Value};

use crate::{skill_manager::SkillManager, tool_registry::Tool};

pub struct SkillLoadTool {
    skills: Arc<SkillManager>,
}

impl SkillLoadTool {
    pub fn new(skills: Arc<SkillManager>) -> Self {
        Self { skills }
    }
}

#[async_trait]
impl Tool for SkillLoadTool {
    fn name(&self) -> &str {
        "skill_load"
    }

    fn description(&self) -> &str {
        "Load the current instructions for an installed skill. Returns the skill name, description, instructions, exact file hash, and absolute SKILL.md path; use that path with read for referenced resources."
    }

    fn concurrency_safe(&self) -> bool {
        true
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "name": {
                    "type": "string",
                    "description": "Installed skill name, such as `code-review`."
                }
            },
            "required": ["name"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let name = args
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("name must be a string".to_owned()))?;
        Ok(json!(self.skills.snapshot(name)?).to_string())
    }
}

#[cfg(test)]
#[path = "skill_load_tests.rs"]
mod tests;
