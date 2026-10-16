use std::sync::Arc;

use async_trait::async_trait;
use rushdino_common::{AppError, Result};
use serde_json::{json, Value};

use crate::{skill_manager::SkillManager, tool_registry::Tool};

pub struct SkillSearchTool {
    skills: Arc<SkillManager>,
}

impl SkillSearchTool {
    pub fn new(skills: Arc<SkillManager>) -> Self {
        Self { skills }
    }
}

#[async_trait]
impl Tool for SkillSearchTool {
    fn name(&self) -> &str {
        "skill_search"
    }

    fn description(&self) -> &str {
        "Search currently installed, enabled skills by name and description. Returns only names and descriptions; use skill_load to read a skill's instructions."
    }

    fn concurrency_safe(&self) -> bool {
        true
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Words describing the skill, such as `release notes` or `code review`."
                },
                "limit": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 10,
                    "default": 5
                }
            },
            "required": ["query"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let query = args
            .get("query")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("query must be a string".to_owned()))?;
        let limit = match args.get("limit") {
            None => 5,
            Some(value) => value
                .as_u64()
                .filter(|limit| (1..=10).contains(limit))
                .ok_or_else(|| {
                    AppError::Validation("limit must be an integer from 1 to 10".to_owned())
                })? as usize,
        };
        let skills = self.skills.search(query, limit)?;
        Ok(json!({"skills": skills}).to_string())
    }
}

#[cfg(test)]
#[path = "skill_search_tests.rs"]
mod tests;
