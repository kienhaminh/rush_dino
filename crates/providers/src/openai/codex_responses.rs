use std::{
    collections::{HashMap, HashSet},
    sync::{OnceLock, RwLock},
};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use reqwest::Client;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use rushdino_common::{AppError, Result};

use crate::types::{ChatChunk, ChatRequest, ChatResponse, OpenAIAuth};

use super::responses_shared::{
    convert_responses_messages, convert_responses_tools, extract_system_prompt,
    process_responses_stream, ConvertResponsesMessagesOptions,
};

const CODEX_URL: &str = "https://chatgpt.com/backend-api/codex/responses";
const JWT_AUTH_CLAIM: &str = "https://api.openai.com/auth";

// The catalog gates models by Codex client compatibility, independently of
// RushDino's app version. See openai/codex release rust-v0.177.1.
const CODEX_CATALOG_VERSION: &str = "0.177.1";
pub const CHATGPT_MODELS_URL: &str = "https://chatgpt.com/backend-api/codex/models";

/// Use the same ChatGPT account as Responses. The platform API catalog has a
/// different authentication contract and does not return Codex model visibility.
pub fn chatgpt_models_request(client: &Client, token: &str) -> Result<reqwest::RequestBuilder> {
    let account_id = extract_account_id(token)?;
    Ok(client
        .get(CHATGPT_MODELS_URL)
        .query(&[("client_version", CODEX_CATALOG_VERSION)])
        .bearer_auth(token)
        .header("chatgpt-account-id", account_id)
        .header("originator", "pi"))
}

fn codex_tool_call_providers() -> HashSet<String> {
    ["openai", "openai-codex", "opencode"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

fn account_id_cache() -> &'static RwLock<HashMap<String, String>> {
    static CACHE: OnceLock<RwLock<HashMap<String, String>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

pub(crate) fn extract_account_id(token: &str) -> Result<String> {
    let token_hash = rushdino_common::digest::sha256_hex(token.as_bytes());
    if let Ok(cache) = account_id_cache().read() {
        if let Some(account_id) = cache.get(&token_hash) {
            return Ok(account_id.clone());
        }
    }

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

    let account_id = payload
        .get(JWT_AUTH_CLAIM)
        .and_then(|v| v.get("chatgpt_account_id"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| AppError::Provider("Failed to extract accountId from token".to_owned()))?;

    if let Ok(mut cache) = account_id_cache().write() {
        if cache.len() >= 64 {
            cache.clear();
        }
        cache.insert(token_hash, account_id.clone());
    }

    Ok(account_id)
}

#[derive(Clone)]
pub struct CodexResponsesProvider {
    client: Client,
    url: String,
    pub model: String,
    auth: OpenAIAuth,
}

impl CodexResponsesProvider {
    #[cfg(test)]
    pub fn new(model: String, access_token: String) -> Self {
        Self::with_auth(
            model,
            OpenAIAuth::Codex {
                access_token: access_token.trim().to_owned(),
            },
        )
    }

    pub fn with_auth(model: String, auth: OpenAIAuth) -> Self {
        let auth = match auth {
            OpenAIAuth::Codex { access_token } => OpenAIAuth::Codex {
                access_token: access_token.trim().to_owned(),
            },
            profile @ OpenAIAuth::CodexProfile { .. } => profile,
        };
        Self {
            client: crate::http::client(),
            url: CODEX_URL.to_owned(),
            model: model.trim().to_owned(),
            auth,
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

        let system_prompt = extract_system_prompt(&request);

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
            if request.tools_off {
                body["tool_choice"] = json!("none");
            }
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
        let access_token = self.auth.oauth_token().await?;
        let account_id = extract_account_id(&access_token)?;
        let (tx, rx) = mpsc::channel(128);

        let cache_key = request.prompt_cache_key.clone();
        let body = self.request_body(request);
        let client = self.client.clone();
        let url = self.url.clone();

        let call_start = tokio::time::Instant::now();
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
            let response = match crate::http::send_stream(request.json(&body), call_start).await {
                Ok(r) => r,
                Err(e) => {
                    let _ = tx.send(ChatChunk::failed(e)).await;
                    return;
                }
            };

            process_responses_stream(response, tx, call_start).await;
        });

        Ok(rx)
    }
}

#[cfg(test)]
#[path = "codex_responses_tests.rs"]
mod tests;
