//! Image generation an agent or the operator runs with `rushdino image generate`: one image from
//! a text prompt, saved under the runtime home's `documents/images`. Auto tries OpenAI OAuth
//! through Codex, then Antigravity Google sign-in, then a Gemini API key when a backend is
//! unavailable or denies auth or quota; a named backend never switches.
use std::{path::PathBuf, sync::Arc, time::Duration};

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use rushdino_common::{
    provider_failure::ProviderFailure, service_usage::ServiceUsageStore, AppError, Result,
};

use crate::{
    caller::Caller,
    system_broker::{ImageGenerationRequest, SharedSystemBroker},
};

#[path = "images_routing.rs"]
mod routing;

pub const RESOLUTIONS: [&str; 3] = ["1K", "2K", "4K"];
pub const ASPECT_RATIOS: [&str; 10] = [
    "1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9", "21:9",
];
pub const PROVIDERS: [&str; 4] = ["auto", "codex", "antigravity", "gemini"];

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageRequest {
    pub prompt: String,
    /// Output name in snake_case, no extension; the saved file is `<timestamp>-<name>.png`.
    pub name: String,
    /// `auto` (the default), `codex`, `antigravity` or `gemini`.
    #[serde(default)]
    pub provider: Option<String>,
    /// `1K` (the default), `2K` or `4K`.
    #[serde(default)]
    pub resolution: Option<String>,
    #[serde(default)]
    pub aspect_ratio: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedImage {
    /// The backend that made it: `codex`, `antigravity` or `gemini`.
    pub provider: &'static str,
    pub path: PathBuf,
    /// Text the model returned alongside the image.
    pub notes: Vec<String>,
    /// Why each earlier backend was skipped under `auto`.
    pub fallback: Vec<String>,
}

pub struct ImageGenerator {
    api_key: Option<String>,
    images_dir: PathBuf,
    endpoint: String,
    usage_store: Option<Arc<ServiceUsageStore>>,
    image_broker: Option<SharedSystemBroker>,
}

/// Longest one Gemini request may take.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(180);
const DEFAULT_ENDPOINT: &str = "https://generativelanguage.googleapis.com/v1beta/models/gemini-3.1-flash-image-preview:generateContent";

impl ImageGenerator {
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

    /// Generates one image for `caller` (none for the operator); the broker refuses a Codex or
    /// Antigravity image inside a command task and while the kill switch is engaged.
    pub async fn generate(
        &self,
        request: ImageRequest,
        caller: Option<&Caller>,
    ) -> Result<GeneratedImage> {
        let prompt = request.prompt.trim();
        if prompt.is_empty() {
            return Err(AppError::Validation("prompt is required".to_owned()));
        }
        let name = request.name.trim();
        if name.is_empty() || name.len() > 120 {
            return Err(AppError::Validation("name is required".to_owned()));
        }
        if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(AppError::Validation(
                "invalid name: use letters, digits and underscores".to_owned(),
            ));
        }
        let resolution = request.resolution.as_deref().unwrap_or("1K");
        if !RESOLUTIONS.contains(&resolution) {
            return Err(AppError::Validation(format!(
                "invalid resolution: {resolution}"
            )));
        }
        let aspect_ratio = request.aspect_ratio.as_deref();
        if let Some(ratio) = aspect_ratio {
            if !ASPECT_RATIOS.contains(&ratio) {
                return Err(AppError::Validation(format!(
                    "invalid aspect_ratio: {ratio}"
                )));
            }
        }
        let provider = request.provider.as_deref().unwrap_or("auto");
        if !PROVIDERS.contains(&provider) {
            return Err(AppError::Validation(format!(
                "invalid image provider: {provider}"
            )));
        }
        let request = ImageGenerationRequest {
            prompt: prompt.to_owned(),
            resolution: resolution.to_owned(),
            aspect_ratio: aspect_ratio.map(str::to_owned),
            run_id: caller.and_then(|caller| caller.run.clone()),
        };
        if provider == "auto" {
            self.generate_auto(&request, name).await
        } else {
            self.generate_provider(provider, &request, name).await
        }
    }
}

impl ImageGenerator {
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
    ) -> Result<GeneratedImage> {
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
                return Err(AppError::ProviderFailed(ProviderFailure::request(
                    &error,
                    CALL_TIMEOUT,
                )));
            }
        };
        if !response.status().is_success() {
            let status = response.status();
            let body: String = response
                .text()
                .await
                .unwrap_or_default()
                .chars()
                .take(300)
                .collect();
            return Err(AppError::ProviderFailed(ProviderFailure::http(
                status, &body,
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
                    tracing::warn!("image generation: unexpected mimeType '{mime}', skipping part");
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

        Ok(GeneratedImage {
            provider: "gemini",
            path: output_path,
            notes: text_lines,
            fallback: Vec::new(),
        })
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
#[path = "images_tests.rs"]
mod tests;
