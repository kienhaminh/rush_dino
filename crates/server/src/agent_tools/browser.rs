//! The `browser` tool: a bot drives its own tab in a browser the server owns
//! ([`crate::browser::BrowserService`]).

use std::sync::Arc;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

use rushdino_agent::{
    caller::TurnAuthority, channel_turn::channel_of_context, ToolCategory, ToolContext,
    ToolMetadata, TypedTool,
};
use rushdino_common::{AppError, Result};

use crate::browser::{BrowserAction, BrowserService, Screen, ScrollDirection};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BrowserToolAction {
    Open,
    Resize,
    Snapshot,
    Click,
    Fill,
    Type,
    Press,
    Select,
    Check,
    Uncheck,
    Hover,
    Scroll,
    Back,
    Forward,
    Reload,
    Wait,
    GetText,
    Screenshot,
    Close,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BrowserArgs {
    pub action: BrowserToolAction,
    pub url: Option<String>,
    #[serde(default)]
    pub private: bool,
    #[schemars(range(min = 240, max = 2560))]
    pub width: Option<u32>,
    #[schemars(range(min = 240, max = 2560))]
    pub height: Option<u32>,
    pub target: Option<String>,
    pub text: Option<String>,
    pub key: Option<String>,
    #[serde(default)]
    pub values: Vec<String>,
    pub direction: Option<String>,
    pub pixels: Option<u32>,
    pub ms: Option<u64>,
    pub interactive_only: Option<bool>,
    #[serde(default)]
    pub full_page: bool,
    pub name: Option<String>,
}

pub struct BrowserTool {
    service: Arc<BrowserService>,
}

impl BrowserTool {
    pub fn new(service: Arc<BrowserService>) -> Self {
        Self { service }
    }
}

#[async_trait]
impl TypedTool for BrowserTool {
    type Args = BrowserArgs;
    type Output = Value;

    const SPEC: &'static rushdino_agent::tool_catalog::ToolSpec =
        &rushdino_agent::tool_catalog::BROWSER_USER;

    /// Returns web pages.
    fn returns_outside_content(&self, _args: &serde_json::Value) -> bool {
        true
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::server_core(Self::SPEC.name, ToolCategory::Web)
    }

    /// The operator's browser is for the operator's own chats: a background session or a turn
    /// from an outside channel never gets it.
    fn offered(&self, ctx: &ToolContext) -> bool {
        ctx.turn != TurnAuthority::Background && channel_of_context(ctx).is_none()
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let action = to_action(args)?;
        let screenshot = matches!(&action, BrowserAction::Screenshot { .. });
        let mut result = self.service.run(ctx, action).await?;
        if screenshot {
            if let Some(path) = result["path"].as_str() {
                result["vision"] = match super::vision::attach_file(ctx, path.into()).await {
                    Ok(metadata) => metadata,
                    Err(error) => {
                        serde_json::json!({"attached": false, "reason": error.to_string()})
                    }
                };
            }
        }
        Ok(result)
    }
}

fn to_action(args: BrowserArgs) -> Result<BrowserAction> {
    let target = || need(args.target.clone(), "target");
    let text = || need(args.text.clone(), "text");
    Ok(match args.action {
        BrowserToolAction::Open => BrowserAction::Open {
            url: need(args.url.clone(), "url")?,
            screen: (args.private || args.width.is_some() || args.height.is_some())
                .then(|| Screen::new(args.width, args.height))
                .transpose()?,
        },
        BrowserToolAction::Resize => BrowserAction::Resize(Screen::new(args.width, args.height)?),
        BrowserToolAction::Snapshot => BrowserAction::Snapshot {
            interactive_only: args.interactive_only.unwrap_or(true),
        },
        BrowserToolAction::Click => BrowserAction::Click { target: target()? },
        BrowserToolAction::Fill => BrowserAction::Fill {
            target: target()?,
            // An empty fill clears the field.
            text: args.text.clone().unwrap_or_default(),
        },
        BrowserToolAction::Type => BrowserAction::Type {
            target: target()?,
            text: text()?,
        },
        BrowserToolAction::Press => BrowserAction::Press {
            key: need(args.key.clone(), "key")?,
        },
        BrowserToolAction::Select => {
            if args.values.is_empty() {
                return Err(AppError::Validation("values is required".into()));
            }
            BrowserAction::Select {
                target: target()?,
                values: args.values.clone(),
            }
        }
        BrowserToolAction::Check => BrowserAction::Check {
            target: target()?,
            checked: true,
        },
        BrowserToolAction::Uncheck => BrowserAction::Check {
            target: target()?,
            checked: false,
        },
        BrowserToolAction::Hover => BrowserAction::Hover { target: target()? },
        BrowserToolAction::Scroll => BrowserAction::Scroll {
            direction: match args.direction.as_deref().map(str::trim) {
                None | Some("down") => ScrollDirection::Down,
                Some("up") => ScrollDirection::Up,
                Some("left") => ScrollDirection::Left,
                Some("right") => ScrollDirection::Right,
                Some(other) => {
                    return Err(AppError::Validation(format!(
                        "direction must be up, down, left or right, not {other}"
                    )))
                }
            },
            pixels: args.pixels,
        },
        BrowserToolAction::Back => BrowserAction::Back,
        BrowserToolAction::Forward => BrowserAction::Forward,
        BrowserToolAction::Reload => BrowserAction::Reload,
        BrowserToolAction::Wait => BrowserAction::Wait {
            text: args.text.clone().filter(|text| !text.trim().is_empty()),
            ms: args.ms,
        },
        BrowserToolAction::GetText => BrowserAction::GetText {
            target: args
                .target
                .clone()
                .filter(|target| !target.trim().is_empty()),
        },
        BrowserToolAction::Screenshot => BrowserAction::Screenshot {
            full_page: args.full_page,
            name: args.name.clone(),
        },
        BrowserToolAction::Close => BrowserAction::Close,
    })
}

fn need(value: Option<String>, key: &str) -> Result<String> {
    super::require_non_empty(value, key)
}

#[cfg(test)]
#[path = "browser_tests.rs"]
mod tests;
