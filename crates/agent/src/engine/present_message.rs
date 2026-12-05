use rushdino_common::{AppError, Result, RichContent};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const MESSAGE_RESULT_KIND: &str = "rushdino.message.presentation.v1";

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PresentMessageResult {
    kind: String,
    pub(crate) output: String,
    pub(crate) rich_content: RichContent,
}

impl PresentMessageResult {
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
