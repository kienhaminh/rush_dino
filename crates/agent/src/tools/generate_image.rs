use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use crate::{
    caller::Caller,
    images::{ImageGenerator, ImageRequest, ASPECT_RATIOS, PROVIDERS, RESOLUTIONS},
    tool_registry::Tool,
};

/// In-process image generation tool backed directly by `ImageGenerator`.
pub struct GenerateImageTool {
    images: Arc<ImageGenerator>,
}

impl GenerateImageTool {
    pub fn new(images: Arc<ImageGenerator>) -> Self {
        Self { images }
    }
}

#[async_trait]
impl Tool for GenerateImageTool {
    fn name(&self) -> &str {
        "generate_image"
    }

    fn timeout(&self) -> Option<Duration> {
        Some(Duration::from_secs(240))
    }

    fn description(&self) -> &str {
        "Generate one PNG image under documents/images from a visual prompt using available \
         Codex, Antigravity, or Gemini backends."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "prompt": { "type": "string", "description": "Complete visual description of the image" },
                "name": { "type": "string", "description": "Descriptive ASCII snake_case output filename without extension" },
                "provider": {
                    "type": "string",
                    "enum": PROVIDERS,
                    "description": "Backend selection: auto (default), codex, antigravity, or gemini"
                },
                "resolution": {
                    "type": "string",
                    "enum": RESOLUTIONS,
                    "description": "Target resolution: 1K (default), 2K, or 4K"
                },
                "aspect_ratio": {
                    "type": "string",
                    "enum": ASPECT_RATIOS,
                    "description": "Optional aspect ratio"
                }
            },
            "required": ["prompt", "name"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let prompt = args
            .get("prompt")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("prompt is required".to_owned()))?
            .to_owned();
        let name = args
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("name is required".to_owned()))?
            .to_owned();

        let caller = Caller::current();
        let generated = self
            .images
            .generate(
                ImageRequest {
                    prompt,
                    name,
                    provider: args
                        .get("provider")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    resolution: args
                        .get("resolution")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    aspect_ratio: args
                        .get("aspect_ratio")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                },
                caller.as_ref(),
            )
            .await?;

        serde_json::to_string_pretty(&generated).map_err(|e| AppError::Agent(e.to_string()))
    }
}
