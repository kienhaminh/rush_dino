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

const MAX_SPEC_DEPTH: usize = 12;
const MAX_SPEC_NODES: usize = 150;

pub struct RenderUiTool;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenderUiArgs {
    /// Short widget header title shown above the interactive canvas.
    #[schemars(length(min = 1, max = MAX_UI_WIDGET_TITLE_CHARS))]
    pub title: String,
    /// Declarative Rust/GPUI UI specification object.
    pub spec: Map<String, Value>,
    /// Concise plain-text summary shown on channels without widget support (such as Telegram) and in search history.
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

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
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

fn validate_ui_spec(spec: &Value) -> Result<()> {
    let root = spec
        .as_object()
        .ok_or_else(|| invalid_spec("spec must be a JSON object"))?;

    let mut count = 0usize;
    let has_body = match root.get("body") {
        Some(Value::Array(arr)) => {
            for child in arr {
                validate_node(child, 0, &mut count)?;
            }
            !arr.is_empty()
        }
        Some(body) => {
            validate_node(body, 0, &mut count)?;
            true
        }
        None => false,
    };
    let has_blocks = match root.get("blocks") {
        Some(blocks) => {
            let arr = blocks
                .as_array()
                .ok_or_else(|| invalid_spec("spec.blocks must be an array of UI nodes"))?;
            for child in arr {
                validate_node(child, 0, &mut count)?;
            }
            !arr.is_empty()
        }
        None => false,
    };
    let has_children = match root.get("children") {
        Some(children) => {
            let arr = children
                .as_array()
                .ok_or_else(|| invalid_spec("spec.children must be an array of UI nodes"))?;
            for child in arr {
                validate_node(child, 0, &mut count)?;
            }
            !arr.is_empty()
        }
        None => false,
    };

    if !has_body && !has_blocks && !has_children {
        return Err(invalid_spec(
            "spec must provide `blocks`, `children`, or a `body` node",
        ));
    }

    Ok(())
}

fn non_empty_str(obj: &Map<String, Value>, key: &str) -> bool {
    obj.get(key)
        .and_then(|v| v.as_str())
        .is_some_and(|s| !s.trim().is_empty())
}

fn validate_node(node: &Value, depth: usize, count: &mut usize) -> Result<()> {
    if depth > MAX_SPEC_DEPTH {
        return Err(invalid_spec(format!(
            "UI tree exceeds maximum nesting depth of {MAX_SPEC_DEPTH}"
        )));
    }
    *count += 1;
    if *count > MAX_SPEC_NODES {
        return Err(invalid_spec(format!(
            "UI tree exceeds maximum node count of {MAX_SPEC_NODES}"
        )));
    }

    let obj = node
        .as_object()
        .ok_or_else(|| invalid_spec("each UI node must be a JSON object"))?;
    let node_type = obj
        .get("type")
        .and_then(|v| v.as_str())
        .ok_or_else(|| invalid_spec("each UI node must include a string `type` field"))?;

    match node_type {
        "stack" | "row" | "grid" | "card" => {
            if node_type == "grid" {
                if let Some(cols) = obj.get("columns").and_then(|v| v.as_u64()) {
                    if !(1..=4).contains(&cols) {
                        return Err(invalid_spec("grid `columns` must be between 1 and 4"));
                    }
                }
            }
            if let Some(children) = obj.get("children") {
                let arr = children.as_array().ok_or_else(|| {
                    invalid_spec(format!("{node_type}.children must be an array"))
                })?;
                for child in arr {
                    validate_node(child, depth + 1, count)?;
                }
            }
        }
        "callout" => {
            if !non_empty_str(obj, "text") {
                return Err(invalid_spec(
                    "callout node requires a non-empty `text` string",
                ));
            }
        }
        "divider" => {}
        "text" => {
            if !obj.get("text").is_some_and(|v| v.is_string()) {
                return Err(invalid_spec("text node requires a `text` string"));
            }
        }
        "kpi" => {
            if !non_empty_str(obj, "label") {
                return Err(invalid_spec("kpi node requires a non-empty `label` string"));
            }
            if obj.get("value").is_none() && !non_empty_str(obj, "expr") {
                return Err(invalid_spec("kpi node requires either `value` or `expr`"));
            }
        }
        "badge" => {
            if !non_empty_str(obj, "label") {
                return Err(invalid_spec(
                    "badge node requires a non-empty `label` string",
                ));
            }
        }
        "progress" => {
            if obj.get("value").is_none() && !non_empty_str(obj, "expr") {
                return Err(invalid_spec(
                    "progress node requires either `value` or `expr`",
                ));
            }
        }
        "tabs" => {
            let tabs = obj
                .get("tabs")
                .and_then(|v| v.as_array())
                .filter(|arr| !arr.is_empty())
                .ok_or_else(|| invalid_spec("tabs node requires a non-empty `tabs` array"))?;
            for tab in tabs {
                let tab_obj = tab
                    .as_object()
                    .ok_or_else(|| invalid_spec("each item in tabs.tabs must be an object"))?;
                if !non_empty_str(tab_obj, "label") {
                    return Err(invalid_spec("each tab requires a non-empty `label`"));
                }
                if let Some(children) = tab_obj.get("children") {
                    let arr = children
                        .as_array()
                        .ok_or_else(|| invalid_spec("tab.children must be an array"))?;
                    for child in arr {
                        validate_node(child, depth + 1, count)?;
                    }
                }
            }
        }
        "segmented" => {
            if !non_empty_str(obj, "state_key") {
                return Err(invalid_spec("segmented node requires `state_key`"));
            }
            let opts = obj
                .get("options")
                .and_then(|v| v.as_array())
                .filter(|arr| !arr.is_empty())
                .ok_or_else(|| invalid_spec("segmented node requires non-empty `options`"))?;
            if opts
                .iter()
                .any(|o| o.as_str().is_none_or(|s| s.trim().is_empty()))
            {
                return Err(invalid_spec(
                    "segmented `options` must be non-empty strings",
                ));
            }
        }
        "slider" => {
            if !non_empty_str(obj, "state_key") {
                return Err(invalid_spec("slider node requires `state_key`"));
            }
            let min = obj
                .get("min")
                .and_then(|v| v.as_f64())
                .ok_or_else(|| invalid_spec("slider node requires numeric `min`"))?;
            let max = obj
                .get("max")
                .and_then(|v| v.as_f64())
                .ok_or_else(|| invalid_spec("slider node requires numeric `max`"))?;
            if !min.is_finite() || !max.is_finite() || min >= max {
                return Err(invalid_spec("slider requires finite `min < max`"));
            }
        }
        "toggle" => {
            if !non_empty_str(obj, "state_key") || !non_empty_str(obj, "label") {
                return Err(invalid_spec("toggle node requires `state_key` and `label`"));
            }
        }
        "accordion" => {
            let items = obj
                .get("items")
                .and_then(|v| v.as_array())
                .filter(|arr| !arr.is_empty())
                .ok_or_else(|| invalid_spec("accordion node requires non-empty `items`"))?;
            for item in items {
                let item_obj = item
                    .as_object()
                    .ok_or_else(|| invalid_spec("accordion item must be an object"))?;
                if !non_empty_str(item_obj, "title") {
                    return Err(invalid_spec("accordion item requires non-empty `title`"));
                }
                if let Some(children) = item_obj.get("children") {
                    let arr = children
                        .as_array()
                        .ok_or_else(|| invalid_spec("accordion item.children must be an array"))?;
                    for child in arr {
                        validate_node(child, depth + 1, count)?;
                    }
                }
            }
        }
        "table" => {
            let cols = obj
                .get("columns")
                .and_then(|v| v.as_array())
                .filter(|arr| !arr.is_empty())
                .ok_or_else(|| invalid_spec("table node requires non-empty `columns`"))?;
            if cols.iter().any(|c| !c.is_string()) {
                return Err(invalid_spec("table `columns` must be strings"));
            }
            if !obj.get("rows").is_some_and(|v| v.is_array()) {
                return Err(invalid_spec("table node requires a `rows` array"));
            }
        }
        "button" => {
            if !non_empty_str(obj, "label") || !non_empty_str(obj, "action") {
                return Err(invalid_spec(
                    "button node requires non-empty `label` and `action`",
                ));
            }
        }
        "chart" => {
            let labels = obj
                .get("labels")
                .and_then(|v| v.as_array())
                .filter(|arr| !arr.is_empty())
                .ok_or_else(|| invalid_spec("chart node requires non-empty `labels`"))?;
            let _ = labels;
            let series = obj
                .get("series")
                .and_then(|v| v.as_array())
                .filter(|arr| !arr.is_empty())
                .ok_or_else(|| invalid_spec("chart node requires non-empty `series`"))?;
            for s in series {
                let s_obj = s
                    .as_object()
                    .ok_or_else(|| invalid_spec("each chart series must be an object"))?;
                let has_vals = s_obj.get("values").is_some_and(|v| v.is_array());
                let has_exprs = s_obj.get("exprs").is_some_and(|v| v.is_array());
                if !has_vals && !has_exprs {
                    return Err(invalid_spec(
                        "each chart series requires either `values` or `exprs` array",
                    ));
                }
            }
        }
        "diagram" => {
            let has_src = non_empty_str(obj, "source");
            let has_graph = obj.get("graph").is_some_and(|v| v.is_object());
            if !has_src && !has_graph {
                return Err(invalid_spec(
                    "diagram node requires either a Mermaid `source` string or a `graph` object",
                ));
            }
        }
        other => {
            return Err(invalid_spec(format!(
                "unsupported UI node type `{other}`; supported types: stack, row, grid, card, callout, divider, text, kpi, badge, progress, tabs, segmented, slider, toggle, accordion, table, button, chart, diagram"
            )));
        }
    }

    Ok(())
}

#[cfg(test)]
#[path = "render_ui_tests.rs"]
mod tests;
