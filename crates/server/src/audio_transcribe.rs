//! Audio transcription via connected subscription/API backends (OpenAI OAuth via confined
//! `codex app-server` Realtime, falling back to Google Gemini API key).

use std::{sync::Arc, time::Duration};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use rushdino_agent::media::documents::MAX_EXTRACTED_TEXT_BYTES;
use serde_json::{json, Value};

use crate::{
    codex_dictation,
    config_store::ConfigStore,
    media_extract::{self, MAX_AUDIO_FILE},
};

const DEFAULT_GEMINI_ENDPOINT: &str =
    "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:generateContent";
const GEMINI_TIMEOUT: Duration = Duration::from_secs(60);
const NO_PROVIDER_MSG: &str = "No audio transcription provider is connected. Sign in with OpenAI (Codex CLI), set a Gemini API key, or use an audio-capable model (e.g. Gemini or GPT-Audio on OpenRouter/Vercel).";
const DICTATION_PROMPT: &str = include_str!("../../catalog/prompts/media/dictation.md");

pub struct AudioTranscriptionService {
    config_store: Arc<ConfigStore>,
    codex_lock: Arc<tokio::sync::Mutex<()>>,
    http: reqwest::Client,
    gemini_endpoint: String,
}

impl AudioTranscriptionService {
    pub fn new(config_store: Arc<ConfigStore>) -> Self {
        Self {
            config_store,
            codex_lock: Arc::new(tokio::sync::Mutex::new(())),
            http: reqwest::Client::new(),
            gemini_endpoint: DEFAULT_GEMINI_ENDPOINT.to_owned(),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_gemini_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.gemini_endpoint = endpoint.into();
        self
    }

    pub async fn transcribe(
        &self,
        bytes: &[u8],
        format_hint: &str,
    ) -> std::result::Result<String, String> {
        if bytes.len() > MAX_AUDIO_FILE {
            return Err("This audio file is too large to transcribe.".to_owned());
        }

        let mut last_error: Option<String> = None;

        // 1. Connected OpenAI OAuth subscription via confined `codex app-server`.
        if codex_dictation::available(
            self.config_store.config_path(),
            self.config_store.credentials_path(),
        )
        .await
        .unwrap_or(false)
        {
            match media_extract::decode_audio_pcm16_24k(bytes, format_hint).await {
                Ok(pcm) => {
                    let _guard = self.codex_lock.lock().await;
                    match codex_dictation::transcribe_pcm16_24k(
                        self.config_store.config_path(),
                        self.config_store.credentials_path(),
                        &pcm,
                    )
                    .await
                    {
                        Ok(text) => {
                            let trimmed = truncate_utf8(text.trim(), MAX_EXTRACTED_TEXT_BYTES);
                            if !trimmed.is_empty() {
                                return Ok(trimmed);
                            }
                        }
                        Err(err) => {
                            let msg = sanitize_error(&err.to_string());
                            tracing::debug!(error = %msg, "codex audio transcription failed");
                            last_error = Some(msg);
                        }
                    }
                }
                Err(err) => {
                    tracing::debug!(err, "ffmpeg pcm16 decode failed for codex transcription");
                    last_error = Some(err.to_owned());
                }
            }
        }

        // 2. Configured Google Gemini API key (`credentials.toml` or `GEMINI_API_KEY`).
        let gemini_key = self
            .config_store
            .load_credentials_with_env_cached()
            .ok()
            .and_then(|creds| creds.gemini_api_key.clone())
            .map(|k| k.trim().to_owned())
            .filter(|k| !k.is_empty());

        if let Some(key) = gemini_key {
            match transcribe_with_gemini(
                &self.http,
                &self.gemini_endpoint,
                &key,
                bytes,
                format_hint,
            )
            .await
            {
                Ok(text) if !text.trim().is_empty() => return Ok(text),
                Ok(_) => {
                    last_error =
                        Some("No speech could be transcribed from this audio file.".to_owned());
                }
                Err(err) => {
                    let msg = sanitize_error(&err.replace(&key, "[redacted]"));
                    tracing::debug!(error = %msg, "gemini audio transcription failed");
                    last_error = Some(msg);
                }
            }
        }

        Err(last_error.unwrap_or_else(|| NO_PROVIDER_MSG.to_owned()))
    }
}

async fn transcribe_with_gemini(
    http: &reqwest::Client,
    endpoint: &str,
    api_key: &str,
    bytes: &[u8],
    format_hint: &str,
) -> std::result::Result<String, String> {
    let (_, mime_type) = media_extract::audio_format_and_mime(bytes, format_hint);
    let body = json!({
        "contents": [{
            "parts": [
                { "text": DICTATION_PROMPT },
                {
                    "inline_data": {
                        "mime_type": mime_type,
                        "data": STANDARD.encode(bytes),
                    }
                }
            ]
        }],
        "generationConfig": { "temperature": 0 }
    });

    let response = http
        .post(endpoint)
        .header("x-goog-api-key", api_key)
        .timeout(GEMINI_TIMEOUT)
        .json(&body)
        .send()
        .await
        .map_err(|_| "Gemini audio transcription request failed.".to_owned())?;

    if !response.status().is_success() {
        return Err(format!(
            "Gemini audio transcription returned HTTP {}.",
            response.status().as_u16()
        ));
    }

    let payload: Value = response
        .json()
        .await
        .map_err(|_| "Gemini audio transcription returned unreadable JSON.".to_owned())?;

    let parts = payload
        .pointer("/candidates/0/content/parts")
        .and_then(Value::as_array)
        .ok_or_else(|| "Gemini audio transcription returned no transcript.".to_owned())?;

    let text = parts
        .iter()
        .filter_map(|part| part.get("text").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n");

    let text = truncate_utf8(text.trim(), MAX_EXTRACTED_TEXT_BYTES);
    if text.is_empty() {
        return Err("No speech could be transcribed from this audio file.".to_owned());
    }
    Ok(text)
}

fn truncate_utf8(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let end = text.floor_char_boundary(max_bytes);
    text[..end].to_owned()
}

fn sanitize_error(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "Audio transcription failed.".to_owned();
    }
    truncate_utf8(trimmed, 240)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{extract::State, routing::post, Json, Router};
    use tokio::sync::Mutex;

    #[derive(Clone)]
    struct CapturedRequest {
        header_key: Option<String>,
        body: Value,
    }

    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Option<CapturedRequest>>>);

    async fn mock_gemini(
        State(captured): State<Captured>,
        headers: axum::http::HeaderMap,
        Json(body): Json<Value>,
    ) -> Json<Value> {
        let header_key = headers
            .get("x-goog-api-key")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        *captured.0.lock().await = Some(CapturedRequest { header_key, body });
        Json(json!({
            "candidates": [{
                "content": {
                    "parts": [{ "text": "Xin chào từ Gemini." }]
                }
            }]
        }))
    }

    #[tokio::test]
    async fn unconfigured_error_explains_connected_providers_without_whisper() {
        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("config.toml");
        let creds_path = dir.path().join("credentials.toml");
        std::fs::write(&config_path, "").unwrap();
        std::fs::write(&creds_path, "").unwrap();
        let store = Arc::new(ConfigStore::new(config_path, creds_path));
        let service = AudioTranscriptionService::new(store);
        let err = service
            .transcribe(b"RIFF\x00\x00\x00\x00WAVE", "wav")
            .await
            .unwrap_err();
        assert!(!err.to_ascii_lowercase().contains("whisper"));
        assert!(err.contains("OpenAI (Codex CLI)"));
        assert!(err.contains("Gemini"));
    }

    #[tokio::test]
    async fn transcribes_audio_via_configured_gemini_api_key() {
        let captured = Captured::default();
        let app = Router::new()
            .route("/generateContent", post(mock_gemini))
            .with_state(captured.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("config.toml");
        let creds_path = dir.path().join("credentials.toml");
        std::fs::write(&config_path, "").unwrap();
        std::fs::write(&creds_path, "gemini_api_key = \"test-gem-key\"\n").unwrap();
        let store = Arc::new(ConfigStore::new(config_path, creds_path));
        let service = AudioTranscriptionService::new(store)
            .with_gemini_endpoint(format!("http://{addr}/generateContent"));

        let transcript = service.transcribe(b"OggSfakeopus", "ogg").await.unwrap();
        assert_eq!(transcript, "Xin chào từ Gemini.");

        let captured = captured.0.lock().await.clone().unwrap();
        assert_eq!(captured.header_key.as_deref(), Some("test-gem-key"));
        assert_eq!(
            captured
                .body
                .pointer("/contents/0/parts/1/inline_data/mime_type")
                .and_then(Value::as_str),
            Some("audio/ogg")
        );
        assert_eq!(
            captured
                .body
                .pointer("/contents/0/parts/1/inline_data/data")
                .and_then(Value::as_str),
            Some(STANDARD.encode(b"OggSfakeopus").as_str())
        );
    }
}
