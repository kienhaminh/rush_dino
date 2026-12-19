use async_trait::async_trait;
use rushdino_common::{
    rich_content::{RichContentBlock, MAX_UI_WIDGET_SUMMARY_CHARS, MAX_UI_WIDGET_TITLE_CHARS},
    AppError, RefusalKind, Result, RichContent,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use uuid::Uuid;

use crate::{
    caller::Turn,
    engine::present_message::PresentMessageResult,
    tool_contract::{ActionScope, ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

pub struct RenderUiTool;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenderUiArgs {
    /// Short widget header title shown above the interactive canvas.
    #[schemars(length(min = 1, max = MAX_UI_WIDGET_TITLE_CHARS))]
    pub title: String,
    /// Declarative Rust/GPUI UI specification object.
    pub spec: Map<String, Value>,
    /// Concise plain-text summary shown in previews and search history.
    #[schemars(length(min = 1, max = MAX_UI_WIDGET_SUMMARY_CHARS))]
    pub summary: String,
}

#[async_trait]
impl TypedTool for RenderUiTool {
    type Args = RenderUiArgs;
    type Output = String;

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::RENDER_UI;

    fn action_scope(&self, _args: &Value) -> ActionScope {
        ActionScope::Conversation
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Messaging)
    }

    fn offered(&self, ctx: &ToolContext) -> bool {
        !crate::channel_turn::serves_telegram(ctx)
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        refuse_widgets_in_telegram(ctx)?;
        if crate::agent_loops::is_provisional_context(ctx) {
            return Err(AppError::forbidden(
                "render_ui_not_available",
                "render_ui is not available: a provisional routine turn returns plain results",
            ));
        }
        if ctx.turn == Turn::Background || ctx.delegation_depth != 0 {
            return Err(AppError::forbidden(
                "render_ui_not_available",
                "render_ui is not available: a background or delegated turn has no user UI",
            ));
        }

        let title = args.title.trim().to_owned();
        let summary = args.summary.trim().to_owned();
        let spec_value = Value::Object(args.spec);
        validate_ui_spec(&spec_value)?;
        let id = format!("ui:{}", Uuid::new_v4());

        let rich_content = RichContent {
            fallback_text: format!("{title}\n{summary}"),
            blocks: vec![RichContentBlock::UiWidget {
                id: id.clone(),
                title,
                spec: spec_value,
                summary,
            }],
        };
        rich_content.validate()?;

        let output = json!({
            "widget_id": id,
            "status": "rendered",
            "note": "Native widget attached to your reply. Keep your closing text brief or omit repeating the widget content."
        })
        .to_string();
        PresentMessageResult::with_output(output, rich_content).encode()
    }
}

fn invalid_spec(message: impl Into<String>) -> AppError {
    AppError::Refused {
        kind: RefusalKind::Invalid,
        code: "render_ui_invalid_spec",
        message: format!(
            "{} (load skill `interactive-ui` for valid YAML node schemas)",
            message.into()
        ),
    }
}

/// Telegram shows plain text, so a turn answering there may not send a widget.
pub(crate) fn refuse_widgets_in_telegram(ctx: &ToolContext) -> Result<()> {
    if crate::channel_turn::serves_telegram(ctx) {
        return Err(AppError::forbidden(
            "widgets_not_in_telegram",
            "Telegram shows plain text only: reply with text, without `render_ui`, `ui` or a ```ui block",
        ));
    }
    Ok(())
}

pub(crate) fn build_ui_widget_from_yaml(
    yaml: &str,
    fallback_summary: &str,
) -> Result<RichContentBlock> {
    let spec_value =
        RichContent::parse_ui_yaml(yaml).map_err(|err| invalid_spec(err.to_string()))?;
    validate_ui_spec(&spec_value)?;

    let title = spec_value
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Interactive view");
    let title = truncate_chars(title, MAX_UI_WIDGET_TITLE_CHARS);

    let summary_src = spec_value
        .get("summary")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fallback_summary.trim());
    let summary_raw = if summary_src.is_empty() {
        title.as_str()
    } else {
        summary_src
    };
    let summary = truncate_chars(summary_raw, MAX_UI_WIDGET_SUMMARY_CHARS);

    Ok(RichContentBlock::UiWidget {
        id: format!("ui:{}", Uuid::new_v4()),
        title,
        spec: spec_value,
        summary,
    })
}

fn truncate_chars(raw: &str, max_chars: usize) -> String {
    if raw.chars().count() <= max_chars {
        return raw.to_owned();
    }
    let mut out: String = raw.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// How many issues a refusal names; the rest are only counted.
const SHOWN_ISSUES: usize = 5;

/// Refuses a spec with anything the desktop would leave out, so the bot fixes it first.
fn validate_ui_spec(spec: &Value) -> Result<()> {
    let issues = rushdino_ui_spec::check(spec);
    if issues.is_empty() {
        return Ok(());
    }
    let mut message = issues
        .iter()
        .take(SHOWN_ISSUES)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join("; ");
    if issues.len() > SHOWN_ISSUES {
        message.push_str(&format!("; and {} more", issues.len() - SHOWN_ISSUES));
    }
    Err(invalid_spec(message))
}

#[cfg(test)]
#[path = "render_ui_tests.rs"]
mod tests;
