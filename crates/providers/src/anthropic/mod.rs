use std::collections::HashMap;

use reqwest::{Client, RequestBuilder};
use serde_json::{json, Value};
use tokio::sync::mpsc;

use rushdino_common::{models::ToolCall, AppError, ProviderFailure, Result};

use crate::types::{AnthropicAuth, ChatChunk, ChatRequest, ChatResponse};

mod request;
mod stream;

#[cfg(test)]
use request::to_anthropic_body;
#[cfg(test)]
use stream::append_tool_partial;

#[derive(Clone)]
pub struct AnthropicProvider {
    client: Client,
    pub model: String,
    auth: AnthropicAuth,
    pub base_url: Option<String>,
}

impl AnthropicProvider {
    pub fn new(model: String, auth: AnthropicAuth) -> Self {
        let auth = match auth {
            AnthropicAuth::ApiKey { api_key } => AnthropicAuth::ApiKey {
                api_key: api_key.trim().to_owned(),
            },
            AnthropicAuth::OAuth { access_token } => AnthropicAuth::OAuth {
                access_token: access_token.trim().to_owned(),
            },
            profile @ AnthropicAuth::OAuthProfile { .. } => profile,
        };
        Self {
            client: crate::http::client(),
            model: model.trim().to_owned(),
            auth,
            base_url: None,
        }
    }

    pub fn with_base_url(mut self, base_url: Option<String>) -> Self {
        self.base_url = base_url
            .map(|u| u.trim().to_owned())
            .filter(|u| !u.is_empty());
        self
    }

    pub fn endpoint(&self) -> String {
        let endpoint = if let Some(base) = &self.base_url {
            format!("{}/v1/messages", base.trim_end_matches('/'))
        } else {
            "https://api.anthropic.com/v1/messages".to_owned()
        };
        if self.is_oauth() {
            format!("{endpoint}?beta=true")
        } else {
            endpoint
        }
    }

    /// Applies the correct authentication headers based on auth method.
    /// OAuth requires Bearer token + specific beta flags + Claude Code identity headers.
    async fn authenticate(&self, req: RequestBuilder) -> Result<RequestBuilder> {
        Ok(match &self.auth {
            AnthropicAuth::ApiKey { api_key } => req.header("x-api-key", api_key),
            AnthropicAuth::OAuth { .. } | AnthropicAuth::OAuthProfile { .. } => req
                .bearer_auth(self.auth.oauth_token().await?)
                .header("anthropic-beta", "claude-code-20250219,oauth-2025-04-20")
                .header("user-agent", "claude-cli/2.1.322")
                .header("accept", "application/json")
                .header("anthropic-dangerous-direct-browser-access", "true")
                .header("x-app", "cli"),
        })
    }

    pub fn is_oauth(&self) -> bool {
        !matches!(self.auth, AnthropicAuth::ApiKey { .. })
    }

    pub async fn chat(&self, mut request: ChatRequest) -> Result<ChatResponse> {
        if self.is_oauth() {
            return ChatResponse::collect(self.stream_chat(request).await?).await;
        }
        let model = request.model.take().unwrap_or_else(|| self.model.clone());
        let body = request::to_anthropic_body(request, model, false, self.is_oauth());

        tracing::debug!(model = %body["model"].as_str().unwrap_or("unknown"), "anthropic chat request");

        let call_start = std::time::Instant::now();
        // A whole reply arrives at once, so this call keeps a total limit.
        let response = crate::http::send(
            self.authenticate(self.client.post(self.endpoint()))
                .await?
                .header("anthropic-version", "2023-06-01")
                .json(&body)
                .timeout(std::time::Duration::from_secs(300)),
        )
        .await
        .map_err(|e| {
            AppError::ProviderFailed(ProviderFailure::request(
                &e,
                std::time::Duration::from_secs(300),
            ))
        })?;

        if !response.status().is_success() {
            let status = response.status();
            let err_body = response.text().await.unwrap_or_default();
            return Err(AppError::ProviderFailed(ProviderFailure::http(
                status, &err_body,
            )));
        }

        let payload: Value = response
            .json()
            .await
            .map_err(|e| AppError::Provider(format!("anthropic parse error: {e}")))?;

        let mut content = String::new();
        let mut thinking: Option<String> = None;
        let mut tool_calls = Vec::new();
        if let Some(arr) = payload.get("content").and_then(Value::as_array) {
            for item in arr {
                if item.get("type").and_then(Value::as_str) == Some("text") {
                    content.push_str(item.get("text").and_then(Value::as_str).unwrap_or_default());
                }
                if item.get("type").and_then(Value::as_str) == Some("thinking") {
                    thinking.get_or_insert_default().push_str(
                        item.get("thinking")
                            .and_then(Value::as_str)
                            .unwrap_or_default(),
                    );
                }
                if item.get("type").and_then(Value::as_str) == Some("tool_use") {
                    tool_calls.push(ToolCall {
                        id: item
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        name: item
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        arguments: item.get("input").cloned().unwrap_or_else(|| json!({})),
                    });
                }
            }
        }

        let usage = stream::parse_anthropic_usage(&payload);
        let total_ms = Some(call_start.elapsed().as_millis() as i64);

        Ok(ChatResponse {
            content,
            tool_calls,
            rich_content: None,
            usage,
            finish_reason: payload
                .get("stop_reason")
                .and_then(Value::as_str)
                .unwrap_or("stop")
                .to_owned(),
            total_ms,
            ttft_ms: None,
            thinking,
            anthropic_content: payload.get("content").and_then(Value::as_array).cloned(),
        })
    }

    pub async fn stream_chat(&self, request: ChatRequest) -> Result<mpsc::Receiver<ChatChunk>> {
        let (tx, rx) = mpsc::channel(128);
        let mut tool_names = HashMap::new();
        if self.is_oauth() {
            for tool in request.tools.as_deref().unwrap_or_default() {
                if tool_names
                    .insert(
                        request::oauth_tool_name(&tool.name).to_owned(),
                        tool.name.clone(),
                    )
                    .is_some()
                {
                    return Err(AppError::Validation(
                        "Claude OAuth tool names collide after normalization".into(),
                    ));
                }
            }
        }
        let model = request.model.clone().unwrap_or_else(|| self.model.clone());
        let body = request::to_anthropic_body(request, model, true, self.is_oauth());

        tracing::debug!(model = %body["model"].as_str().unwrap_or("unknown"), "anthropic stream_chat request");

        let call_start = tokio::time::Instant::now();
        let response = crate::http::send_stream(
            self.authenticate(self.client.post(self.endpoint()))
                .await?
                .header("anthropic-version", "2023-06-01")
                .json(&body),
            call_start,
        )
        .await
        .map_err(AppError::ProviderFailed)?;

        stream::spawn_anthropic_stream(tx, response, call_start, tool_names);

        Ok(rx)
    }
}

#[cfg(test)]
#[path = "anthropic_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "anthropic_effort_tests.rs"]
mod effort_tests;

#[cfg(test)]
#[path = "anthropic_finish_tests.rs"]
mod finish_tests;
