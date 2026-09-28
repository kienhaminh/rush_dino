use std::collections::VecDeque;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{ChildStdin, ChildStdout},
};

use rushdino_common::{AppError, Result};

const MAX_JSON_LINE_BYTES: usize = 64 * 1024 * 1024;
const MAX_BUFFERED_NOTIFICATIONS: usize = 1024;
const MAX_IMAGE_BYTES: usize = 32 * 1024 * 1024;
const MAX_IMAGE_DIMENSION: u32 = 32_768;
const MAX_IMAGE_PIXELS: u64 = 100_000_000;

pub(super) struct Client {
    stdin: ChildStdin,
    stdout: Lines,
    next_id: u64,
    notifications: VecDeque<(Value, usize)>,
    notification_bytes: usize,
}

impl Client {
    pub(super) fn new(stdin: ChildStdin, stdout: ChildStdout) -> Self {
        Self {
            stdin,
            stdout: Lines::new(stdout),
            next_id: 1,
            notifications: VecDeque::new(),
            notification_bytes: 0,
        }
    }

    pub(super) async fn notify(&mut self, method: &str, params: Value) -> Result<()> {
        self.write(json!({"method": method, "params": params}))
            .await
    }

    pub(super) async fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        self.request_inner(method, params)
            .await
            .map_err(|error| AppError::Agent(format!("Codex image request {method}: {error}")))
    }

    async fn request_inner(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id = self.next_id.checked_add(1).ok_or_else(failed)?;
        self.write(json!({"id": id, "method": method, "params": params}))
            .await?;

        loop {
            let message = self.stdout.next().await?.ok_or_else(failed)?;
            if message.get("method").and_then(Value::as_str).is_some() {
                if message.get("id").is_some() {
                    return Err(if is_auth_refresh_request(&message) {
                        reconnect()
                    } else {
                        failed()
                    });
                }
                self.buffer_notification(message)?;
                continue;
            }

            let Some(response_id) = message.get("id") else {
                return Err(failed());
            };
            if response_id != id {
                return Err(failed());
            }
            if message.get("error").is_some() {
                return Err(if is_unauthorized(&message["error"]) {
                    reconnect()
                } else {
                    failed()
                });
            }
            return message.get("result").cloned().ok_or_else(failed);
        }
    }

    pub(super) async fn image_result(&mut self, thread_id: &str, turn_id: &str) -> Result<Vec<u8>> {
        let mut image: Option<String> = None;
        loop {
            let message = self.next_notification().await?.ok_or_else(failed)?;
            if message.get("id").is_some() {
                return if is_auth_refresh_request(&message) {
                    Err(reconnect())
                } else {
                    Err(failed())
                };
            }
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
                        return Err(reconnect());
                    }
                }
                "item/started" => {
                    if params["threadId"].as_str() == Some(thread_id)
                        && params["turnId"].as_str() == Some(turn_id)
                    {
                        let item_type = params["item"]["type"].as_str().ok_or_else(failed)?;
                        if !matches!(
                            item_type,
                            "userMessage" | "agentMessage" | "reasoning" | "imageGeneration"
                        ) {
                            return Err(unsupported_action());
                        }
                    }
                }
                _ => {}
            }
        }
    }

    async fn write(&mut self, value: Value) -> Result<()> {
        let mut line = serde_json::to_vec(&value).map_err(|_| failed())?;
        if line.len() > MAX_JSON_LINE_BYTES {
            return Err(failed());
        }
        line.push(b'\n');
        self.stdin.write_all(&line).await.map_err(|_| failed())?;
        self.stdin.flush().await.map_err(|_| failed())
    }
}

struct Lines {
    stdout: ChildStdout,
    pending: Vec<u8>,
    scanned: usize,
}

impl Lines {
    fn new(stdout: ChildStdout) -> Self {
        Self {
            stdout,
            pending: Vec::new(),
            scanned: 0,
        }
    }

    async fn next(&mut self) -> Result<Option<Value>> {
        let mut chunk = [0; 16 * 1024];
        loop {
            if let Some(end) = self.pending[self.scanned..]
                .iter()
                .position(|byte| *byte == b'\n')
                .map(|end| end + self.scanned)
            {
                if end > MAX_JSON_LINE_BYTES {
                    return Err(failed());
                }
                let mut line: Vec<u8> = self.pending.drain(..=end).collect();
                self.scanned = 0;
                line.pop();
                if line.is_empty() {
                    return Err(failed());
                }
                return serde_json::from_slice(&line)
                    .map(Some)
                    .map_err(|_| failed());
            }
            if self.pending.len() > MAX_JSON_LINE_BYTES {
                return Err(failed());
            }
            let read = self.stdout.read(&mut chunk).await.map_err(|_| failed())?;
            if read == 0 {
                return if self.pending.is_empty() {
                    Ok(None)
                } else {
                    Err(failed())
                };
            }
            let previous_len = self.pending.len();
            self.pending.extend_from_slice(&chunk[..read]);
            self.scanned = previous_len;
        }
    }
}

impl Client {
    fn buffer_notification(&mut self, message: Value) -> Result<()> {
        let method = message["method"].as_str().ok_or_else(failed)?;
        if !matches!(
            method,
            "item/completed" | "item/started" | "turn/completed" | "error"
        ) {
            return Ok(());
        }
        let size = serde_json::to_vec(&message).map_err(|_| failed())?.len();
        if size > MAX_JSON_LINE_BYTES
            || self.notifications.len() >= MAX_BUFFERED_NOTIFICATIONS
            || self.notification_bytes.saturating_add(size) > MAX_JSON_LINE_BYTES
        {
            return Err(failed());
        }
        self.notification_bytes += size;
        self.notifications.push_back((message, size));
        Ok(())
    }

    async fn next_notification(&mut self) -> Result<Option<Value>> {
        if let Some((message, size)) = self.notifications.pop_front() {
            self.notification_bytes = self.notification_bytes.saturating_sub(size);
            return Ok(Some(message));
        }
        self.stdout.next().await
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
    validate_png(&image)?;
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

fn validate_png(image: &[u8]) -> Result<()> {
    let mut offset = 8usize;
    let mut first_chunk = true;
    let mut has_image_data = false;
    loop {
        let header_end = offset.checked_add(8).ok_or_else(failed)?;
        if header_end > image.len() {
            return Err(failed());
        }
        let length = u32::from_be_bytes(image[offset..offset + 4].try_into().map_err(|_| failed())?)
            as usize;
        let kind = &image[offset + 4..header_end];
        let data_end = header_end.checked_add(length).ok_or_else(failed)?;
        let chunk_end = data_end.checked_add(4).ok_or_else(failed)?;
        if chunk_end > image.len() {
            return Err(failed());
        }
        if first_chunk {
            if kind != b"IHDR" || length != 13 {
                return Err(failed());
            }
            let mut crc_input = Vec::with_capacity(17);
            crc_input.extend_from_slice(kind);
            crc_input.extend_from_slice(&image[header_end..data_end]);
            if crc32(&crc_input)
                != u32::from_be_bytes(
                    image[data_end..chunk_end]
                        .try_into()
                        .map_err(|_| failed())?,
                )
            {
                return Err(failed());
            }
            first_chunk = false;
        }
        if kind == b"IDAT" && length > 0 {
            has_image_data = true;
        }
        if kind == b"IEND" {
            if length != 0 || !has_image_data || chunk_end != image.len() {
                return Err(failed());
            }
            return Ok(());
        }
        offset = chunk_end;
    }
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = 0u32.wrapping_sub(crc & 1);
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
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

fn failed() -> AppError {
    AppError::Agent("Codex image generation failed; reconnect OpenAI and try again".to_owned())
}

fn unsupported_action() -> AppError {
    AppError::Agent("Codex image generation attempted an unsupported action".to_owned())
}

fn reconnect() -> AppError {
    AppError::Agent(
        "Codex image generation needs a refreshed OpenAI connection; reconnect and try again"
            .to_owned(),
    )
}

fn quota_exceeded() -> AppError {
    AppError::Agent("Codex image generation quota exceeded".to_owned())
}
