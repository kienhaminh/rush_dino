use async_trait::async_trait;
use rushdino_common::{AppError, Result, RichContent};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::tool_registry::Tool;

const MESSAGE_RESULT_KIND: &str = "rushdino.message.presentation.v1";
const MESSAGE_DESCRIPTION: &str =
    "Attach formatted blocks to the final assistant message: formatted text, code blocks, link lists, images and link buttons.";

pub struct PresentMessageTool;

impl PresentMessageTool {
    pub fn new() -> Self {
        Self
    }
}

impl Default for PresentMessageTool {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PresentMessageResult {
    kind: String,
    pub(crate) output: String,
    pub(crate) rich_content: RichContent,
}

impl PresentMessageResult {
    fn new(rich_content: RichContent) -> Self {
        let output = format!(
            "structured presentation accepted with {} blocks",
            rich_content.blocks.len()
        );
        Self::with_output(output, rich_content)
    }

    pub(crate) fn with_output(output: String, rich_content: RichContent) -> Self {
        Self {
            kind: MESSAGE_RESULT_KIND.to_owned(),
            output,
            rich_content,
        }
    }

    pub(crate) fn encode(&self) -> Result<String> {
        serde_json::to_string(self)
            .map_err(|error| AppError::Validation(format!("invalid message result: {error}")))
    }

    pub(crate) fn decode(output: &str) -> Result<Option<Self>> {
        let Ok(value) = serde_json::from_str::<Value>(output) else {
            return Ok(None);
        };
        if value.get("kind").and_then(Value::as_str) != Some(MESSAGE_RESULT_KIND) {
            return Ok(None);
        }
        let result: Self = serde_json::from_value(value)
            .map_err(|error| AppError::Validation(format!("invalid message result: {error}")))?;
        result.rich_content.validate()?;
        Ok(Some(result))
    }
}

#[async_trait]
impl Tool for PresentMessageTool {
    fn name(&self) -> &str {
        "message"
    }

    fn description(&self) -> &str {
        MESSAGE_DESCRIPTION
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "fallbackText": {
                    "type": "string",
                    "description": "Required plain-text fallback that older clients can display."
                },
                "blocks": {
                    "type": "array",
                    "minItems": 1,
                    "items": {
                        "type": "object",
                        "properties": {
                            "type": {
                                "type": "string",
                                "enum": ["formatted_text", "code_block", "link_list", "image", "link_buttons"]
                            }
                        },
                        "required": ["type"]
                    }
                }
            },
            "required": ["fallbackText", "blocks"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        validate_root_fields(&args)?;
        let rich_content = RichContent::from_tool_value(&args)?;
        rich_content.validate()?;
        PresentMessageResult::new(rich_content).encode()
    }
}

fn validate_root_fields(args: &Value) -> Result<()> {
    let object = args
        .as_object()
        .ok_or_else(|| AppError::Validation("message arguments must be an object".to_owned()))?;
    if object
        .keys()
        .any(|key| !matches!(key.as_str(), "fallbackText" | "blocks"))
    {
        return Err(AppError::Validation(
            "message arguments may contain only fallbackText and blocks".to_owned(),
        ));
    }
    Ok(())
}
