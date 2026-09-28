use std::{path::PathBuf, sync::Arc};

use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use chrono::Utc;
use serde_json::{json, Value};

use rushdino_common::{service_usage::ServiceUsageStore, AppError, Result};

use crate::{
    system_broker::{ImageGenerationRequest, SharedSystemBroker},
    tool_registry::Tool,
    tools::bash::current_tool_execution_context,
};

pub struct ImageTool {
    api_key: Option<String>,
    images_dir: PathBuf,
    endpoint: String,
    usage_store: Option<Arc<ServiceUsageStore>>,
    image_broker: Option<SharedSystemBroker>,
}

const DEFAULT_ENDPOINT: &str = "https://generativelanguage.googleapis.com/v1beta/models/gemini-3.1-flash-image-preview:generateContent";

impl ImageTool {
    pub fn new(api_key: Option<String>, images_dir: PathBuf) -> Self {
        Self {
            api_key,
            images_dir,
            endpoint: DEFAULT_ENDPOINT.to_owned(),
            usage_store: None,
            image_broker: None,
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

    pub fn with_image_broker(mut self, broker: SharedSystemBroker) -> Self {
        self.image_broker = Some(broker);
        self
    }
}

#[async_trait]
impl Tool for ImageTool {
    fn name(&self) -> &str {
        "image"
    }

    fn description(&self) -> &str {
        "Generate an image from a text prompt. Automatically uses connected OpenAI OAuth \
        through Codex CLI, otherwise Gemini. Set provider to codex, gemini, or antigravity to choose explicitly. \
        Antigravity uses the signed-in Antigravity CLI account. \
        Saves the result as a PNG under ~/.rushdino/documents/images/ \
        and returns the file path."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "provider": {
                    "type": "string",
                    "enum": ["auto", "codex", "gemini", "antigravity"],
                    "description": "auto prefers OpenAI OAuth through installed Codex CLI; otherwise Gemini. antigravity uses installed agy with its Google sign-in. Errors do not switch providers."
                },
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
                    "description": "Target resolution (default: 1K). CLI backends choose final output dimensions."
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
        let prompt = args
            .get("prompt")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| AppError::Validation("prompt is required".to_owned()))?;

        let filename = args
            .get("filename")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty() && value.len() <= 120)
            .ok_or_else(|| AppError::Validation("filename is required".to_owned()))?;

        if !filename
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            return Err(AppError::Validation("invalid filename".to_owned()));
        }

        let resolution = args
            .get("resolution")
            .and_then(Value::as_str)
            .unwrap_or("1K");
        if !matches!(resolution, "1K" | "2K" | "4K") {
            return Err(AppError::Validation(format!(
                "invalid resolution: {resolution}"
            )));
        }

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

        let provider = args
            .get("provider")
            .and_then(Value::as_str)
            .unwrap_or("auto");
        let use_codex = match provider {
            "codex" => true,
            "gemini" | "antigravity" => false,
            "auto" => match &self.image_broker {
                Some(broker) => broker.codex_image_available().await?,
                None => false,
            },
            _ => return Err(AppError::Validation("invalid image provider".to_owned())),
        };
        if use_codex || provider == "antigravity" {
            let antigravity = provider == "antigravity";
            let broker = self.image_broker.as_ref().ok_or_else(|| {
                AppError::Agent(if antigravity {
                    "Install Antigravity CLI and sign in with Google to create images".into()
                } else {
                    "Connect OpenAI OAuth in Settings to create images with Codex".into()
                })
            })?;
            let request = ImageGenerationRequest {
                prompt: prompt.to_owned(),
                resolution: resolution.to_owned(),
                aspect_ratio: aspect_ratio.map(str::to_owned),
                run_id: current_tool_execution_context().and_then(|context| context.run_id),
            };
            let bytes = if antigravity {
                broker.generate_antigravity_image(request).await?
            } else {
                broker.generate_codex_image(request).await?
            };
            let output = self.output_path(filename)?;
            tokio::fs::write(&output, bytes).await?;
            if let Some(usage_store) = &self.usage_store {
                usage_store
                    .record(
                        if antigravity { "antigravity" } else { "codex" },
                        "image_generation",
                        None,
                    )
                    .await;
            }
            return Ok(format!(
                "Provider: {}\nImage saved: {}",
                if antigravity {
                    "Antigravity (Google sign-in)"
                } else {
                    "Codex (OpenAI OAuth)"
                },
                output.display()
            ));
        }
        let api_key = self.api_key.as_deref().map(str::trim).filter(|key| !key.is_empty())
            .ok_or_else(|| AppError::Validation("OpenAI OAuth unavailable; GEMINI_API_KEY missing. Connect OpenAI or set the Gemini key in Settings.".to_owned()))?;
        let output_path = self.output_path(filename)?;

        self.generate_gemini(api_key, prompt, resolution, aspect_ratio, output_path)
            .await
    }
}

impl ImageTool {
    fn output_path(&self, filename: &str) -> Result<PathBuf> {
        std::fs::create_dir_all(&self.images_dir)
            .map_err(|e| AppError::Agent(format!("failed to save image: {e}")))?;
        let timestamp = Utc::now().format("%Y-%m-%d-%H-%M-%S-%f").to_string();
        let output_filename = format!("{timestamp}-{filename}.png");
        Ok(self.images_dir.join(output_filename))
    }

    async fn generate_gemini(
        &self,
        api_key: &str,
        prompt: &str,
        resolution: &str,
        aspect_ratio: Option<&str>,
        output_path: PathBuf,
    ) -> Result<String> {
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
