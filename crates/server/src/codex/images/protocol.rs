use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::Value;
use tokio::process::{ChildStdin, ChildStdout};

use crate::codex_app_server::{Dialect, HandshakeStage};
use rushdino_common::{
    provider_failure::{ProviderErrorKind, ProviderFailure},
    AppError, Result,
};

const MAX_IMAGE_BYTES: usize = 32 * 1024 * 1024;
const MAX_IMAGE_DIMENSION: u32 = 32_768;
const MAX_IMAGE_PIXELS: u64 = 100_000_000;

struct Images;

impl Dialect for Images {
    const MAX_LINE_BYTES: usize = 64 * 1024 * 1024;
    const MAX_QUEUED_MESSAGES: usize = 1024;
    const MAX_QUEUED_BYTES: usize = 64 * 1024 * 1024;
    const QUEUED: &'static [&'static str] =
        &["item/completed", "item/started", "turn/completed", "error"];
    const ANSWERS_REQUESTS: bool = false;

    fn failed() -> AppError {
        failed()
    }
    fn request_error(request: &Value) -> AppError {
        if is_auth_refresh_request(request) {
            reconnect()
        } else {
            failed()
        }
    }
    fn response_error(error: &Value) -> AppError {
        if is_unauthorized(error) {
            reconnect()
        } else {
            failed()
        }
    }
}

pub(super) struct Client(crate::codex_app_server::Client<Images>);

impl Client {
    pub(super) fn new(stdin: ChildStdin, stdout: ChildStdout) -> Self {
        Self(crate::codex_app_server::Client::new(stdin, stdout))
    }

    pub(super) async fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        self.0
            .request(method, params)
            .await
            .map_err(|error| Self::map_request_error(method, error))
    }

    pub(super) async fn handshake(
        &mut self,
        client_name: &str,
        auth: &crate::codex_oauth::CodexOAuthAuth,
    ) -> Result<()> {
        self.0
            .handshake(client_name, auth)
            .await
            .map_err(|(stage, error)| match stage {
                HandshakeStage::Initialize => Self::map_request_error("initialize", error),
                HandshakeStage::Initialized => error,
                HandshakeStage::Login => Self::map_request_error("account/login/start", error),
            })
    }

    fn map_request_error(method: &str, error: AppError) -> AppError {
        match error {
            AppError::ProviderFailed(mut failure) => {
                failure.message = format!("Codex image request {method}: {}", failure.message);
                AppError::ProviderFailed(failure)
            }
            other => AppError::Agent(format!("Codex image request {method}: {other}")),
        }
    }

    pub(super) async fn image_result(&mut self, thread_id: &str, turn_id: &str) -> Result<Vec<u8>> {
        let mut image: Option<String> = None;
        loop {
            let message = self.0.next_notification().await?;
            let Some(method) = message.get("method").and_then(Value::as_str) else {
                return Err(failed());
            };
            let params = &message["params"];
            match method {
                "item/completed" => {
                    if params["threadId"].as_str() != Some(thread_id)
                        || params["turnId"].as_str() != Some(turn_id)
                    {
                        continue;
                    }
                    let item = &params["item"];
                    let item_type = item["type"].as_str().ok_or_else(failed)?;
                    if item_type != "imageGeneration" {
                        if !matches!(item_type, "userMessage" | "agentMessage" | "reasoning") {
                            return Err(unsupported_action());
                        }
                        continue;
                    }
                    if item["failure"].is_object() {
                        if image.is_some() {
                            return Err(incomplete_image());
                        }
                        return Err(
                            if item["failure"]["type"].as_str() == Some("usageLimitExceeded") {
                                quota_exceeded()
                            } else {
                                failed()
                            },
                        );
                    }
                    if item["status"].as_str() != Some("completed") {
                        continue;
                    }
                    let result = item["result"].as_str().ok_or_else(failed)?;
                    if result.is_empty() || image.is_some() {
                        return Err(AppError::Agent(
                            "Codex returned no image data or multiple images".to_owned(),
                        ));
                    }
                    image = Some(result.to_owned());
                }
                "turn/completed" => {
                    if params["threadId"].as_str() != Some(thread_id)
                        || params["turn"]["id"].as_str() != Some(turn_id)
                    {
                        continue;
                    }
                    if params["turn"]["status"].as_str() != Some("completed") {
                        if image.is_some() {
                            return Err(incomplete_image());
                        }
                        return Err(turn_error(&params["turn"]["error"]));
                    }
                    let image = image.as_deref().ok_or_else(|| {
                        AppError::Agent("Codex finished without generating an image".to_owned())
                    })?;
                    return decode_png(image).map_err(|_| {
                        AppError::Agent("Codex returned invalid PNG image data".to_owned())
                    });
                }
                "error" => {
                    if params["threadId"].as_str() == Some(thread_id)
                        && params["turnId"].as_str() == Some(turn_id)
                        && is_unauthorized(&params["error"])
                    {
                        return Err(if image.is_some() {
                            incomplete_image()
                        } else {
                            reconnect()
                        });
                    }
                }
                "item/started"
                    if params["threadId"].as_str() == Some(thread_id)
                        && params["turnId"].as_str() == Some(turn_id) =>
                {
                    let item_type = params["item"]["type"].as_str().ok_or_else(failed)?;
                    if !matches!(
                        item_type,
                        "userMessage" | "agentMessage" | "reasoning" | "imageGeneration"
                    ) {
                        return Err(unsupported_action());
                    }
                }
                _ => {}
            }
        }
    }
}

fn decode_png(data: &str) -> Result<Vec<u8>> {
    let encoded = data.strip_prefix("data:image/png;base64,").unwrap_or(data);
    let max_encoded = MAX_IMAGE_BYTES.saturating_mul(4).div_ceil(3) + 8;
    if encoded.is_empty() || encoded.len() > max_encoded {
        return Err(failed());
    }
    let image = STANDARD.decode(encoded).map_err(|_| failed())?;
    if image.len() > MAX_IMAGE_BYTES || image.get(..8) != Some(b"\x89PNG\r\n\x1a\n") {
        return Err(failed());
    }
    crate::image_artifacts::validate_png(&image).map_err(|_| failed())?;
    let width = u32::from_be_bytes(image[16..20].try_into().map_err(|_| failed())?);
    let height = u32::from_be_bytes(image[20..24].try_into().map_err(|_| failed())?);
    if width == 0
        || height == 0
        || width > MAX_IMAGE_DIMENSION
        || height > MAX_IMAGE_DIMENSION
        || u64::from(width) * u64::from(height) > MAX_IMAGE_PIXELS
    {
        return Err(failed());
    }
    Ok(image)
}

fn is_auth_refresh_request(message: &Value) -> bool {
    message["method"].as_str().is_some_and(|method| {
        let method = method.to_ascii_lowercase();
        method.contains("chatgptauthtokens") && method.contains("refresh")
    })
}

fn is_unauthorized(value: &Value) -> bool {
    value["code"].as_i64() == Some(401)
        || value["data"]["codexErrorInfo"].as_str() == Some("unauthorized")
        || value["codexErrorInfo"].as_str() == Some("unauthorized")
}

fn turn_error(value: &Value) -> AppError {
    if is_unauthorized(value) {
        return reconnect();
    }
    let info = &value["codexErrorInfo"];
    if matches!(
        info.as_str(),
        Some("usageLimitExceeded" | "rateLimitExceeded")
    ) {
        return quota_exceeded();
    }
    for kind in [
        "httpConnectionFailed",
        "responseStreamConnectionFailed",
        "responseStreamDisconnected",
        "responseTooManyFailedAttempts",
    ] {
        if let Some(connection) = info.get(kind) {
            return match connection["httpStatusCode"].as_u64() {
                Some(401) => reconnect(),
                Some(429) => quota_exceeded(),
                _ => AppError::Agent(
                    "Codex image generation connection failed; check network access and retry"
                        .to_owned(),
                ),
            };
        }
    }
    AppError::Agent("Codex image generation turn failed".to_owned())
}

fn incomplete_image() -> AppError {
    AppError::Agent(
        "Codex image generation failed after producing image data; request not repeated".into(),
    )
}

fn failed() -> AppError {
    AppError::Agent("Codex image generation failed; reconnect OpenAI and try again".to_owned())
}

fn unsupported_action() -> AppError {
    AppError::Agent("Codex image generation attempted an unsupported action".to_owned())
}

fn reconnect() -> AppError {
    AppError::ProviderFailed(ProviderFailure {
        kind: ProviderErrorKind::Rejected,
        http_status: Some(401),
        message:
            "Codex image generation needs a refreshed OpenAI connection; reconnect and try again"
                .into(),
    })
}

fn quota_exceeded() -> AppError {
    AppError::ProviderFailed(ProviderFailure {
        kind: ProviderErrorKind::RateLimited,
        http_status: Some(429),
        message: "Codex image generation quota exceeded".into(),
    })
}
