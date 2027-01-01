//! Unified `skills` tool (`list | search | load | save | delete`) backed by [`PluginManager`].
use async_trait::async_trait;
use serde_json::{Value, json};

use crate::{
    constants::SKILL_SEARCH_DEFAULT_LIMIT,
    plugin::{NewSkill, PluginManager},
    react_loop::ToolOutput,
    tool_registry::Tool,
};

#[derive(Clone)]
pub struct SkillsTool {
    plugins: PluginManager,
}

impl SkillsTool {
    pub fn new(plugins: PluginManager) -> Self {
        Self { plugins }
    }
}

#[async_trait]
impl Tool for SkillsTool {
    fn name(&self) -> &str {
        "skills"
    }

    fn description(&self) -> &str {
        "Discover, load, create, or delete Agent Skills from core, user skills, and enabled plugins. Use action 'load' before following a skill workflow."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["list", "search", "load", "save", "delete"],
                    "description": "Operation to perform on skills."
                },
                "query": {
                    "type": "string",
                    "description": "Search keywords (required for 'search')."
                },
                "name": {
                    "type": "string",
                    "description": "Exact kebab-case skill name (required for 'load', 'save', 'delete')."
                },
                "file": {
                    "type": "string",
                    "description": "Optional relative file inside the skill folder (e.g. 'references/guide.md') for 'load'."
                },
                "description": {
                    "type": "string",
                    "description": "1-2 sentence description stating what the skill does and when to use it (required for 'save')."
                },
                "instructions": {
                    "type": "string",
                    "description": "Markdown instructions body (required for 'save')."
                },
                "category": {
                    "type": "string",
                    "description": "Optional category for 'save'."
                },
                "tags": {
                    "type": "string",
                    "description": "Optional comma-separated search tags for 'save'."
                }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, args: Value) -> ToolOutput {
        let Some(action) = args.get("action").and_then(Value::as_str) else {
            return ToolOutput::err("missing required string parameter 'action'");
        };
        match action {
            "list" => match self.plugins.list_skills().await {
                Ok(items) => ToolOutput::ok(format_list(&items)),
                Err(err) => ToolOutput::err(err.to_string()),
            },
            "search" => {
                let Some(query) = args
                    .get("query")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    return ToolOutput::err("action 'search' requires non-empty 'query'");
                };
                match self
                    .plugins
                    .search_skills(query, SKILL_SEARCH_DEFAULT_LIMIT)
                    .await
                {
                    Ok(items) => ToolOutput::ok(format_list(&items)),
                    Err(err) => ToolOutput::err(err.to_string()),
                }
            }
            "load" => {
                let Some(name) = args
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    return ToolOutput::err("action 'load' requires non-empty 'name'");
                };
                let file = args
                    .get("file")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                match self.plugins.load_skill(name, file).await {
                    Ok(content) => ToolOutput::ok(content),
                    Err(err) => ToolOutput::err(err.to_string()),
                }
            }
            "save" => {
                let Some(name) = args.get("name").and_then(Value::as_str) else {
                    return ToolOutput::err("action 'save' requires 'name'");
                };
                let Some(description) = args.get("description").and_then(Value::as_str) else {
                    return ToolOutput::err("action 'save' requires 'description'");
                };
                let Some(instructions) = args.get("instructions").and_then(Value::as_str) else {
                    return ToolOutput::err("action 'save' requires 'instructions'");
                };
                let category = args
                    .get("category")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let tags = args
                    .get("tags")
                    .and_then(Value::as_str)
                    .map(|raw| {
                        raw.split(',')
                            .map(|s| s.trim().to_owned())
                            .filter(|s| !s.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();
                match self
                    .plugins
                    .save_user_skill(NewSkill {
                        name: name.to_owned(),
                        description: description.to_owned(),
                        instructions: instructions.to_owned(),
                        category,
                        tags,
                    })
                    .await
                {
                    Ok(saved) => ToolOutput::ok(format!("Saved skill '{}'.", saved.name)),
                    Err(err) => ToolOutput::err(err.to_string()),
                }
            }
            "delete" => {
                let Some(name) = args.get("name").and_then(Value::as_str) else {
                    return ToolOutput::err("action 'delete' requires 'name'");
                };
                match self.plugins.delete_user_skill(name).await {
                    Ok(()) => ToolOutput::ok(format!("Deleted skill '{}'.", name.trim())),
                    Err(err) => ToolOutput::err(err.to_string()),
                }
            }
            other => ToolOutput::err(format!(
                "unknown action '{other}' (expected list, search, load, save, or delete)"
            )),
        }
    }
}

fn format_list(items: &[crate::plugin::SkillRecord]) -> String {
    if items.is_empty() {
        return "No matching skills.".into();
    }
    items
        .iter()
        .map(|s| {
            let scope = s
                .plugin_id
                .as_deref()
                .map(|p| format!(" [plugin:{p}]"))
                .unwrap_or_default();
            format!("- {}{}: {}", s.name, scope, s.description)
        })
        .collect::<Vec<_>>()
        .join("\n")
}
