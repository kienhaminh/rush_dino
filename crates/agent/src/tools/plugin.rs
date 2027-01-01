//! Fixed gateway tool `plugin` (`list | describe | call`) so top-level `tools[]` stays
//! invariant for prompt caching even when plugins are installed or toggled mid-session.
use async_trait::async_trait;
use rushdino_common::models::ToolCall;
use serde_json::{Value, json};

use crate::{
    plugin::{PluginContext, PluginManager},
    react_loop::{ToolExecutor, ToolOutput},
    tool_registry::{Tool, ToolRegistry},
};

#[derive(Clone)]
pub struct PluginTool {
    plugins: PluginManager,
    ctx: PluginContext,
}

impl PluginTool {
    pub fn new(plugins: PluginManager, ctx: PluginContext) -> Self {
        Self { plugins, ctx }
    }

    async fn build_enabled_registry(&self) -> Result<ToolRegistry, String> {
        let mut reg = ToolRegistry::new();
        self.plugins
            .register_enabled_tools(&mut reg, &self.ctx)
            .await
            .map_err(|e| e.to_string())?;
        Ok(reg)
    }
}

#[async_trait]
impl Tool for PluginTool {
    fn name(&self) -> &str {
        "plugin"
    }

    fn description(&self) -> &str {
        "Discover enabled plugins and inspect or call their runtime tools without changing the top-level tool schema."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["list", "describe", "call"],
                    "description": "list enabled plugins/tools/skills, describe a tool's schema, or call a plugin tool."
                },
                "tool": {
                    "type": "string",
                    "description": "Exact plugin tool name (required for 'describe' and 'call')."
                },
                "arguments": {
                    "type": "object",
                    "description": "JSON arguments object passed to the target plugin tool (for 'call')."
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
            "list" => self.exec_list().await,
            "describe" => self.exec_describe(&args).await,
            "call" => self.exec_call(&args).await,
            other => ToolOutput::err(format!(
                "unknown action '{other}' (expected list, describe, or call)"
            )),
        }
    }
}

impl PluginTool {
    async fn exec_list(&self) -> ToolOutput {
        let plugins = match self.plugins.list_plugins().await {
            Ok(items) => items,
            Err(err) => return ToolOutput::err(err.to_string()),
        };
        let enabled: Vec<_> = plugins.into_iter().filter(|p| p.enabled).collect();
        if enabled.is_empty() {
            return ToolOutput::ok("No plugins are currently enabled.");
        }
        let registry = match self.build_enabled_registry().await {
            Ok(reg) => reg,
            Err(err) => return ToolOutput::err(err),
        };
        let active_tools: Vec<String> =
            registry.definitions().into_iter().map(|d| d.name).collect();

        let mut lines = Vec::with_capacity(enabled.len() + 1);
        for p in enabled {
            let skills = if p.skills.is_empty() {
                "none".to_owned()
            } else {
                p.skills.join(", ")
            };
            lines.push(format!("- {} ({}): skills=[{}]", p.id, p.name, skills));
        }
        let tools_line = if active_tools.is_empty() {
            "Active plugin tools: none".to_owned()
        } else {
            format!("Active plugin tools: {}", active_tools.join(", "))
        };
        lines.push(tools_line);
        ToolOutput::ok(lines.join("\n"))
    }

    async fn exec_describe(&self, args: &Value) -> ToolOutput {
        let Some(tool_name) = args
            .get("tool")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return ToolOutput::err("action 'describe' requires non-empty 'tool'");
        };
        let registry = match self.build_enabled_registry().await {
            Ok(reg) => reg,
            Err(err) => return ToolOutput::err(err),
        };
        let Some(def) = registry
            .definitions()
            .into_iter()
            .find(|d| d.name == tool_name)
        else {
            return ToolOutput::err(format!(
                "plugin tool '{tool_name}' is not available (check enabled plugins with plugin(action=\"list\"))"
            ));
        };
        let payload = json!({
            "name": def.name,
            "description": def.description,
            "parameters": def.parameters,
        });
        ToolOutput::ok(
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string()),
        )
    }

    async fn exec_call(&self, args: &Value) -> ToolOutput {
        let Some(tool_name) = args
            .get("tool")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return ToolOutput::err("action 'call' requires non-empty 'tool'");
        };
        let registry = match self.build_enabled_registry().await {
            Ok(reg) => reg,
            Err(err) => return ToolOutput::err(err),
        };
        if !registry.definitions().iter().any(|d| d.name == tool_name) {
            return ToolOutput::err(format!(
                "plugin tool '{tool_name}' is not enabled or does not exist"
            ));
        }
        let call_args = args.get("arguments").cloned().unwrap_or_else(|| json!({}));
        registry
            .execute(&ToolCall {
                id: format!("plugin:{tool_name}"),
                name: tool_name.to_owned(),
                arguments: call_args,
            })
            .await
    }
}
