use std::sync::Arc;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    react_loop::ToolOutput,
    tool_registry::{Tool, parse_args},
};

pub use crate::constants::MAX_STATUS_CHARS;

/// Callback invoked whenever the bot publishes a new live status line.
pub type StatusCallback = Arc<dyn Fn(String) + Send + Sync>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateStatusArgs {
    status: String,
}

/// Trims and collapses whitespace in a status line, enforcing `1..=80` characters.
pub fn normalize_status(raw: &str) -> Result<String, String> {
    let text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let len = text.chars().count();
    if len == 0 || len > MAX_STATUS_CHARS {
        return Err(format!(
            "status must have 1 to {MAX_STATUS_CHARS} characters"
        ));
    }
    Ok(text)
}

/// Lets a bot publish a short live status line while working on multi-step requests.
pub struct StatusTool {
    on_status: Option<StatusCallback>,
}

impl StatusTool {
    pub fn new(on_status: Option<StatusCallback>) -> Self {
        Self { on_status }
    }
}

#[async_trait]
impl Tool for StatusTool {
    fn name(&self) -> &str {
        "update_status"
    }

    fn description(&self) -> &str {
        "Publish a short live status line (1-80 chars) describing current work."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "status": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": MAX_STATUS_CHARS,
                    "description": "Concise progress update shown to the user."
                }
            },
            "required": ["status"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value) -> ToolOutput {
        let parsed: UpdateStatusArgs = match parse_args(args) {
            Ok(v) => v,
            Err(err) => return err,
        };
        let text = match normalize_status(&parsed.status) {
            Ok(t) => t,
            Err(msg) => return ToolOutput::err(msg),
        };
        if let Some(cb) = &self.on_status {
            cb(text.clone());
        }
        ToolOutput::ok(json!({ "status": "updated", "text": text }).to_string())
    }
}
