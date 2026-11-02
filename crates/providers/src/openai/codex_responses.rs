use std::collections::HashSet;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use reqwest::Client;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use rushdino_common::{AppError, Result};

use crate::types::{ChatChunk, ChatRequest, ChatResponse};

use super::responses_shared::{
    convert_responses_messages, convert_responses_tools, process_responses_stream,
    ConvertResponsesMessagesOptions,
};

const CODEX_URL: &str = "https://chatgpt.com/backend-api/codex/responses";
const JWT_AUTH_CLAIM: &str = "https://api.openai.com/auth";

fn codex_tool_call_providers() -> HashSet<String> {
    ["openai", "openai-codex", "opencode"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

pub(crate) fn extract_account_id(token: &str) -> Result<String> {
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 3 {
        return Err(AppError::Provider(
            "Failed to extract accountId from token: invalid token format".to_owned(),
        ));
    }

    let decoded = URL_SAFE_NO_PAD
        .decode(parts[1])
        .map_err(|_| AppError::Provider("Failed to extract accountId from token".to_owned()))?;

    let payload: Value = serde_json::from_slice(&decoded)
        .map_err(|_| AppError::Provider("Failed to extract accountId from token".to_owned()))?;

    payload
        .get(JWT_AUTH_CLAIM)
        .and_then(|v| v.get("chatgpt_account_id"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| AppError::Provider("Failed to extract accountId from token".to_owned()))
}

#[derive(Clone)]
pub struct CodexResponsesProvider {
    client: Client,
    url: String,
    pub model: String,
    pub access_token: String,
}

impl CodexResponsesProvider {
    pub fn new(model: String, access_token: String) -> Self {
        Self {
            client: crate::http::client(),
            url: CODEX_URL.to_owned(),
            model: model.trim().to_owned(),
            access_token: access_token.trim().to_owned(),
        }
    }

    pub async fn chat(&self, request: ChatRequest) -> Result<ChatResponse> {
        let rx = self.stream_chat(request).await?;
        ChatResponse::collect(rx).await
    }

    /// The Responses body for `request`; its `prompt_cache_key` keeps one conversation's calls on a
    /// shared prompt cache.
    fn request_body(&self, request: ChatRequest) -> Value {
        let cache_key = request.prompt_cache_key.clone();
        let allowed_providers = codex_tool_call_providers();
        let model_id = request.model.clone().unwrap_or_else(|| self.model.clone());

        let system_prompt: Option<String> = request
            .messages
            .iter()
            .find(|m| m.role == rushdino_common::models::Role::System)
            .map(|m| m.content.clone());

        let conversation: Vec<rushdino_common::models::Message> = request
            .messages
            .into_iter()
            .filter(|m| m.role != rushdino_common::models::Role::System)
            .collect();

        let opts = ConvertResponsesMessagesOptions {
            include_system_prompt: false,
        };
        let messages = convert_responses_messages(
            &conversation,
            system_prompt.as_deref(),
            false,
            false,
            &allowed_providers,
            "openai-codex",
            &opts,
        );

        let is_reasoning = request
            .thinking_level
            .as_ref()
            .and_then(|l| l.openai_reasoning_effort())
            .is_some();

        // Guard: OpenAI Responses API rejects empty `input` arrays with
        // "missing_required_parameter". Ensure at least one user input exists.
        let messages = if messages.is_empty() {
            vec![json!({
                "role": "user",
                "content": [{ "type": "input_text", "text": "Continue." }]
            })]
        } else {
            messages
        };

        // `request.max_tokens` is not sent: the ChatGPT backend does not accept
        // an output cap, so a connection test here is bounded only by its timeout.
        let mut body = json!({
            "model": model_id,
            "store": false,
            "stream": true,
            "instructions": system_prompt,
            "input": messages,
            "text": { "verbosity": "medium" },
            "include": ["reasoning.encrypted_content"],
            "tool_choice": "auto",
            "parallel_tool_calls": true,
        });

        if let Some(tools) = &request.tools {
            body["tools"] = json!(convert_responses_tools(tools, None));
        }

        if is_reasoning {
            let effort = request
                .thinking_level
                .as_ref()
                .and_then(|l| l.openai_reasoning_effort())
                .unwrap_or("medium");
            body["reasoning"] = json!({ "effort": effort, "summary": "auto" });
        }

        if let Some(key) = cache_key {
            body["prompt_cache_key"] = json!(key);
        }
        body
    }

    pub async fn stream_chat(&self, request: ChatRequest) -> Result<mpsc::Receiver<ChatChunk>> {
        let account_id = extract_account_id(&self.access_token)?;
        let (tx, rx) = mpsc::channel(128);

        let cache_key = request.prompt_cache_key.clone();
        let body = self.request_body(request);
        let client = self.client.clone();
        let url = self.url.clone();
        let access_token = self.access_token.clone();

        let call_start = std::time::Instant::now();
        crate::spawn_stream(tx.clone(), async move {
            let request = client
                .post(url)
                .bearer_auth(&access_token)
                .header("chatgpt-account-id", &account_id)
                .header("OpenAI-Beta", "responses=experimental")
                .header("originator", "pi")
                .header("accept", "text/event-stream");
            // The ChatGPT backend routes a session to the machine holding its prompt cache.
            let request = match &cache_key {
                Some(key) => request.header("session_id", key),
                None => request,
            };
            let response = match crate::http::send(request.json(&body)).await {
                Ok(r) => r,
                Err(e) => {
                    let _ = tx
                        .send(ChatChunk::failed(
                            rushdino_common::ProviderFailure::request(
                                &e,
                                crate::http::READ_TIMEOUT,
                            ),
                        ))
                        .await;
                    return;
                }
            };

            if !response.status().is_success() {
                let status = response.status();
                let body_text = response.text().await.unwrap_or_default();
                let _ = tx
                    .send(ChatChunk::failed(rushdino_common::ProviderFailure::http(
                        status, &body_text,
                    )))
                    .await;
                return;
            }

            process_responses_stream(response, tx, call_start).await;
        });

        Ok(rx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rushdino_common::models::{Message, Role};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A token whose payload names the ChatGPT account, as the sign-in token does.
    fn token() -> String {
        let payload = URL_SAFE_NO_PAD
            .encode(json!({JWT_AUTH_CLAIM: {"chatgpt_account_id": "acct"}}).to_string());
        format!("e30.{payload}.sig")
    }

    /// The raw HTTP request one Codex call sends, read by a server that then fails it.
    async fn sent(prompt_cache_key: Option<&str>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut provider = CodexResponsesProvider::new("gpt-6-luna".into(), token());
        provider.url = format!("http://{}/responses", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut raw = Vec::new();
            let mut buffer = [0u8; 4096];
            loop {
                let read = socket.read(&mut buffer).await.unwrap();
                raw.extend_from_slice(&buffer[..read]);
                let text = String::from_utf8_lossy(&raw).to_string();
                if let Some(end) = text.find("\r\n\r\n") {
                    let length: usize = text[..end]
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|n| n.trim().parse().unwrap())
                        })
                        .unwrap_or(0);
                    if raw.len() >= end + 4 + length {
                        break;
                    }
                }
                if read == 0 {
                    break;
                }
            }
            socket
                .write_all(b"HTTP/1.1 500 Internal Server Error\r\ncontent-length: 0\r\n\r\n")
                .await
                .unwrap();
            String::from_utf8_lossy(&raw).to_string()
        });
        let request = ChatRequest {
            messages: vec![
                Message::new("s", Role::System, "You are Dino."),
                Message::new("u", Role::User, "hi"),
            ],
            tools: None,
            temperature: None,
            max_tokens: None,
            model: None,
            thinking_level: None,
            prompt_cache_key: prompt_cache_key.map(str::to_owned),
            system_layers: None,
        };
        let _ = provider.chat(request).await;
        server.await.unwrap()
    }

    #[tokio::test]
    async fn a_conversation_keeps_its_calls_on_one_prompt_cache() {
        let keyed = sent(Some("conv-1")).await.to_ascii_lowercase();
        assert!(keyed.contains("\r\nsession_id: conv-1\r\n"), "{keyed}");
        assert!(keyed.contains("\"prompt_cache_key\":\"conv-1\""), "{keyed}");

        let unkeyed = sent(None).await.to_ascii_lowercase();
        assert!(!unkeyed.contains("session_id:"), "{unkeyed}");
        assert!(!unkeyed.contains("prompt_cache_key"), "{unkeyed}");
    }
}
