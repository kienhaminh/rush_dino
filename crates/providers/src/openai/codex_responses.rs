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

use crate::types::{ChatChunk, ChatRequest, ChatResponse, OpenAIAuth, ThinkingLevel};

use super::responses_shared::{
    convert_responses_messages, convert_responses_tools, extract_system_prompt,
    process_responses_stream, ConvertResponsesMessagesOptions,
};

#[path = "codex_websocket.rs"]
mod websocket;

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

const ROUTING_HINT: &str = "x-codex-routing-hint";

// Codex sends this advisory hint before the backend sees the request body.
// Derive it from each payload so a Standard retry cannot retain Fast routing.
fn routing_hint(body: &Value) -> Option<String> {
    let model = body.get("model")?.as_str()?;
    if model.is_empty()
        || !model
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    {
        return None;
    }
    let tier = if body.get("service_tier").and_then(Value::as_str) == Some("priority") {
        ";tier=priority"
    } else {
        ""
    };
    Some(format!("model={model}{tier}"))
}

fn computer_session(key: &str) -> bool {
    key.strip_prefix("computer-use:")
        .is_some_and(|id| !id.is_empty())
}

fn retry_standard(body: &mut Value, failure: &rushdino_common::ProviderFailure) -> bool {
    if failure.http_status != Some(400) || !failure.message.contains("service_tier") {
        return false;
    }
    body.as_object_mut()
        .and_then(|fields| fields.remove("service_tier"))
        .is_some()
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

        if let Some(effort) = request
            .thinking_level
            .as_ref()
            .and_then(ThinkingLevel::openai_reasoning_effort)
        {
            body["reasoning"] = json!({ "effort": effort, "summary": "auto" });
        } else if matches!(request.thinking_level, Some(ThinkingLevel::Off))
            && request
                .tools
                .as_ref()
                .is_some_and(|tools| !tools.is_empty())
            && cache_key.as_deref().is_some_and(computer_session)
            && matches!(model_id.as_str(), "gpt-6-luna" | "gpt-5.6-luna")
        {
            // Luna has no off setting. Keep its default for tool-free safety reviews.
            body["reasoning"] = json!({ "effort": "low" });
        }

        // Fast consumes more quota. Only desktop decisions and their dedicated
        // reviews use it, and only on the Codex model that advertises Fast.
        if model_id == "gpt-6-luna" && cache_key.as_deref().is_some_and(computer_session) {
            body["service_tier"] = json!("priority");
        }
        if let Some(key) = cache_key {
            body["prompt_cache_key"] = json!(key);
        }
        body
    }

    pub async fn stream_chat(&self, request: ChatRequest) -> Result<mpsc::Receiver<ChatChunk>> {
        self.stream_with_window(request, None).await
    }

    pub async fn stream_with_window(
        &self,
        request: ChatRequest,
        window: Option<Box<dyn crate::WindowFeed>>,
    ) -> Result<mpsc::Receiver<ChatChunk>> {
        let access_token = self.auth.oauth_token().await?;
        let account_id = extract_account_id(&access_token)?;
        let (tx, rx) = mpsc::channel(128);

        let cache_key = request.prompt_cache_key.clone();
        let mut body = self.request_body(request);
        let client = self.client.clone();
        let url = self.url.clone();

        let call_start = tokio::time::Instant::now();
        crate::spawn_stream(tx.clone(), async move {
            if let Some(session) = cache_key.as_deref().filter(|key| computer_session(key)) {
                // The Codex backend can report "default" even for a Fast request.
                // Record the selection independently of response metadata.
                tracing::debug!(
                    requested_tier = body
                        .get("service_tier")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("standard"),
                    "Codex computer request"
                );
                if websocket::stream(
                    &url,
                    (&access_token, &account_id),
                    session,
                    window,
                    &mut body,
                    &tx,
                    call_start,
                )
                .await
                {
                    return;
                }
                tracing::debug!("Using HTTP for Codex computer request");
            }
            let send = |payload: &Value| {
                let mut request = client
                    .post(&url)
                    .bearer_auth(&access_token)
                    .header("chatgpt-account-id", &account_id)
                    .header("OpenAI-Beta", "responses=experimental")
                    .header("originator", "pi")
                    .header("accept", "text/event-stream");
                if let Some(key) = &cache_key {
                    request = request.header("session_id", key);
                }
                if let Some(hint) = routing_hint(payload) {
                    request = request.header(ROUTING_HINT, hint);
                }
                crate::http::send_stream(request.json(payload), call_start)
            };
            let mut response = send(&body).await;
            // Only retry a rejected parameter before the stream starts. Never
            // replay partial output or turn quota failures into extra requests.
            if response
                .as_ref()
                .is_err_and(|error| retry_standard(&mut body, error))
            {
                tracing::debug!("Codex rejected Fast, retrying at standard speed");
                response = send(&body).await;
            }
            let response = match response {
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
