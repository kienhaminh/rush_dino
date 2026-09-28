use std::{path::PathBuf, sync::Arc};

use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use chrono::Utc;
use serde_json::{json, Value};

use rushdino_common::{service_usage::ServiceUsageStore, AppError, Result};

use crate::tool_registry::Tool;

pub struct ImageTool {
    api_key: Option<String>,
    images_dir: PathBuf,
    endpoint: String,
    usage_store: Option<Arc<ServiceUsageStore>>,
}

const DEFAULT_ENDPOINT: &str = "https://generativelanguage.googleapis.com/v1beta/models/gemini-3.1-flash-image-preview:generateContent";

impl ImageTool {
    pub fn new(api_key: Option<String>, images_dir: PathBuf) -> Self {
        Self {
            api_key,
            images_dir,
            endpoint: DEFAULT_ENDPOINT.to_owned(),
            usage_store: None,
        }
    }

    pub fn with_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = endpoint.into();
        self
    }

    pub fn with_usage_store(mut self, usage_store: Arc<ServiceUsageStore>) -> Self {
        self.usage_store = Some(usage_store);
        self
    }
}

#[async_trait]
impl Tool for ImageTool {
    fn name(&self) -> &str {
        "image"
    }

    fn description(&self) -> &str {
        "Generate an image from a text prompt using Gemini. \
        Saves the result as a PNG under ~/.rushdino/documents/images/ \
        and returns the file path."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "prompt": {
                    "type": "string",
                    "description": "Image description"
                },
                "filename": {
                    "type": "string",
                    "description": "Output name in snake_case, ≤3 words, no extension (e.g. hero_robot_icon)"
                },
                "resolution": {
                    "type": "string",
                    "enum": ["1K", "2K", "4K"],
                    "description": "Output resolution (default: 1K)"
                },
                "aspect_ratio": {
                    "type": "string",
                    "enum": ["1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9", "21:9"],
                    "description": "Output aspect ratio (optional; model picks freely if omitted)"
                }
            },
            "required": ["prompt", "filename"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        // 1. Validate API key
        let api_key = self
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .ok_or_else(|| AppError::Validation("GEMINI_API_KEY missing".to_owned()))?;

        // 2. Extract required params
        let prompt = args
            .get("prompt")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("prompt is required".to_owned()))?;

        let filename = args
            .get("filename")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("filename is required".to_owned()))?;

        // 3. Validate filename (no path traversal)
        if filename.contains('/') || filename.contains('\\') || filename.contains("..") {
            return Err(AppError::Validation("invalid filename".to_owned()));
        }

        // 4. Validate resolution
        let resolution = args
            .get("resolution")
            .and_then(Value::as_str)
            .unwrap_or("1K");
        if !matches!(resolution, "1K" | "2K" | "4K") {
            return Err(AppError::Validation(format!(
                "invalid resolution: {resolution}"
            )));
        }

        // 5. Validate aspect_ratio
        const VALID_RATIOS: &[&str] = &[
            "1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9", "21:9",
        ];
        let aspect_ratio = args.get("aspect_ratio").and_then(Value::as_str);
        if let Some(ratio) = aspect_ratio {
            if !VALID_RATIOS.contains(&ratio) {
                return Err(AppError::Validation(format!(
                    "invalid aspect_ratio: {ratio}"
                )));
            }
        }

        // 6. Prepare output path
        std::fs::create_dir_all(&self.images_dir)
            .map_err(|e| AppError::Agent(format!("failed to save image: {e}")))?;

        let timestamp = Utc::now().format("%Y-%m-%d-%H-%M-%S").to_string();
        let output_filename = format!("{timestamp}-{filename}.png");
        let output_path = self.images_dir.join(&output_filename);

        // 7. Build request body
        let mut image_config = json!({ "imageSize": resolution });
        if let Some(ratio) = aspect_ratio {
            image_config["aspectRatio"] = json!(ratio);
        }

        let body = json!({
            "contents": [{ "parts": [{ "text": prompt }] }],
            "generationConfig": {
                "responseModalities": ["TEXT", "IMAGE"],
                "imageConfig": image_config
            }
        });

        // 8. Make HTTP request.
        let client = reqwest::Client::new();
        let response = client
            .post(&self.endpoint)
            .header("x-goog-api-key", api_key)
            .json(&body)
            .send()
            .await;
        let response = match response {
            Ok(response) => response,
            Err(error) => {
                if let Some(usage_store) = &self.usage_store {
                    usage_store.record("gemini", "generate_content", None).await;
                }
                return Err(AppError::Agent(format!("image request error: {error}")));
            }
        };
        if !response.status().is_success() {
            return Err(AppError::Agent(format!(
                "image generation failed: HTTP {}",
                response.status().as_u16()
            )));
        }
        let usage_id = if let Some(usage_store) = &self.usage_store {
            Some(
                usage_store
                    .record_pending("gemini", "generate_content")
                    .await,
            )
        } else {
            None
        };
        let response: Value = response
            .json()
            .await
            .map_err(|error| AppError::Agent(format!("image response parse error: {error}")))?;
        if let (Some(usage_store), Some(usage_id)) = (&self.usage_store, usage_id) {
            usage_store
                .set_estimated_cost(usage_id, gemini_image_cost(&response))
                .await;
        }

        // 9. Parse response parts
        let parts = response
            .pointer("/candidates/0/content/parts")
            .and_then(Value::as_array)
            .ok_or_else(|| AppError::Agent("no image returned by model".to_owned()))?;

        let mut text_lines: Vec<String> = Vec::new();
        let mut image_saved = false;

        for part in parts {
            if !image_saved {
                if let Some(text) = part.get("text").and_then(Value::as_str) {
                    text_lines.push(text.to_owned());
                    continue;
                }
            }

            if let Some(inline_data) = part.get("inlineData") {
                let mime = inline_data
                    .get("mimeType")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if !mime.starts_with("image/") {
                    tracing::warn!("image tool: unexpected mimeType '{mime}', skipping part");
                    continue;
                }

                let data_str = inline_data
                    .get("data")
                    .and_then(Value::as_str)
                    .ok_or_else(|| AppError::Agent("inlineData missing data field".to_owned()))?;

                let bytes = BASE64
                    .decode(data_str)
                    .map_err(|e| AppError::Agent(format!("failed to decode image data: {e}")))?;

                std::fs::write(&output_path, &bytes)
                    .map_err(|e| AppError::Agent(format!("failed to save image: {e}")))?;

                image_saved = true;
                break;
            }
        }

        if !image_saved {
            return Err(AppError::Agent("no image returned by model".to_owned()));
        }

        // 10. Build return string
        let mut result = text_lines.join("\n");
        if !result.is_empty() {
            result.push('\n');
        }
        result.push_str(&format!("Image saved: {}", output_path.display()));

        Ok(result)
    }
}

fn gemini_image_cost(response: &Value) -> Option<f64> {
    let usage = response.get("usageMetadata")?;
    let input_tokens = usage.get("promptTokenCount")?.as_u64()?;
    let candidate_tokens = usage.get("candidatesTokenCount")?.as_u64()?;
    let thinking_tokens = usage.get("thoughtsTokenCount")?.as_u64()?;
    let details = usage.get("candidatesTokensDetails")?.as_array()?;

    let mut output_text_tokens = 0_u64;
    let mut output_image_tokens = 0_u64;
    let mut detail_total = 0_u64;
    for detail in details {
        let tokens = detail.get("tokenCount")?.as_u64()?;
        detail_total = detail_total.checked_add(tokens)?;
        match detail.get("modality")?.as_str()? {
            "TEXT" => output_text_tokens = output_text_tokens.checked_add(tokens)?,
            "IMAGE" => output_image_tokens = output_image_tokens.checked_add(tokens)?,
            _ => return None,
        }
    }
    if detail_total != candidate_tokens {
        return None;
    }

    Some(
        (input_tokens as f64 * 0.5
            + (output_text_tokens.checked_add(thinking_tokens)? as f64 * 3.0)
            + output_image_tokens as f64 * 60.0)
            / 1_000_000.0,
    )
}

#[cfg(test)]
mod tests {
    use super::ImageTool;
    use crate::tool_registry::Tool;
    use serde_json::json;
    use tempfile::tempdir;

    #[tokio::test]
    async fn rejects_invalid_inputs() {
        let cases = [
            (
                None,
                json!({"prompt": "a cat", "filename": "test_cat"}),
                "GEMINI_API_KEY missing",
            ),
            (
                Some("   "),
                json!({"prompt": "a cat", "filename": "test_cat"}),
                "GEMINI_API_KEY missing",
            ),
            (
                Some("fake-key"),
                json!({"prompt": "x", "filename": "foo/bar"}),
                "invalid filename",
            ),
            (
                Some("fake-key"),
                json!({"prompt": "x", "filename": "../etc/passwd"}),
                "invalid filename",
            ),
            (
                Some("fake-key"),
                json!({"prompt": "x", "filename": "test_img", "resolution": "8K"}),
                "invalid resolution",
            ),
            (
                Some("fake-key"),
                json!({"prompt": "x", "filename": "test_img", "aspect_ratio": "5:3"}),
                "invalid aspect_ratio",
            ),
        ];

        for (api_key, input, expected_error) in cases {
            let dir = tempdir().unwrap();
            let tool = ImageTool::new(api_key.map(str::to_owned), dir.path().to_path_buf());
            let err = tool.execute(input).await.unwrap_err();
            let msg = err.to_string();
            assert!(
                msg.contains(expected_error),
                "expected {expected_error:?}, got: {msg}"
            );
        }
    }
}
