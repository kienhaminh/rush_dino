//! `app_guide`: the desktop app, screen by screen, from `rushdino_catalog::guide`.
use async_trait::async_trait;
use rushdino_catalog::guide::{Screen, SCREENS};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use crate::tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppGuideArgs {
    /// A screen's id or name from the list, such as `board`, `Board` or `Settings › Providers`.
    pub screen: Option<String>,
}

pub struct AppGuideTool;

/// `Settings › MCP servers` -> `settings_mcp_servers`.
fn key(text: &str) -> String {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("_")
}

/// The screen a bot named by id, by its full name, or by the last part of its name, with or
/// without `Settings ›`.
fn find(name: &str) -> Option<&'static Screen> {
    let wanted = key(name);
    let bare = wanted.strip_prefix("settings_").unwrap_or(&wanted);
    SCREENS.iter().find(|screen| {
        let full = key(screen.name);
        let last = key(screen.name.rsplit('›').next().unwrap_or(screen.name));
        [screen.id, full.as_str(), last.as_str()]
            .iter()
            .any(|known| *known == wanted || *known == bare)
    })
}

fn index() -> Value {
    json!({
        "screens": SCREENS.iter().map(|screen| json!({
            "id": screen.id,
            "name": screen.name,
            "where": screen.location,
            "summary": screen.summary,
        })).collect::<Vec<_>>(),
    })
}

#[async_trait]
impl TypedTool for AppGuideTool {
    type Args = AppGuideArgs;
    type Output = Value;

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::APP_GUIDE;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Runtime).with_concurrency_safe(true)
    }

    /// Outside chats do not use the operator's app.
    fn offered(&self, ctx: &ToolContext) -> bool {
        ctx.channel_receipt_id.is_none() && !ctx.channel_group
    }

    fn action_scope(&self, _args: &Value) -> crate::ActionScope {
        crate::ActionScope::Conversation
    }

    async fn call(&self, _ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let Some(name) = args.screen.filter(|name| !name.trim().is_empty()) else {
            return Ok(index());
        };
        let screen = find(&name).ok_or_else(|| {
            let ids: Vec<&str> = SCREENS.iter().map(|screen| screen.id).collect();
            AppError::Validation(format!("No screen `{name}`. Screens: {}", ids.join(", ")))
        })?;
        Ok(json!({
            "id": screen.id,
            "name": screen.name,
            "where": screen.location,
            "summary": screen.summary,
            "bot_tools": screen.tools,
            "docs": screen.docs.iter().map(|part| json!({
                "source": part.source,
                "text": part.text,
            })).collect::<Vec<_>>(),
        }))
    }
}

#[cfg(test)]
#[path = "app_guide_tests.rs"]
mod tests;
