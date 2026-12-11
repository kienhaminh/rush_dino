use std::collections::HashMap;

use reqwest::{Client, RequestBuilder};
use tokio::sync::mpsc;

use rushdino_common::{AppError, Result};

use crate::types::{AnthropicAuth, ChatChunk, ChatRequest, ChatResponse};

mod request;
mod stream;

#[cfg(test)]
use request::to_anthropic_body;
#[cfg(test)]
use stream::append_tool_partial;

pub(crate) const CLAUDE_CLI_USER_AGENT: &str = "claude-cli/2.1.322";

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
                .header("user-agent", CLAUDE_CLI_USER_AGENT)
                .header("accept", "application/json")
                .header("anthropic-dangerous-direct-browser-access", "true")
                .header("x-app", "cli"),
        })
    }

    pub fn is_oauth(&self) -> bool {
        !matches!(self.auth, AnthropicAuth::ApiKey { .. })
    }

    pub async fn chat(&self, request: ChatRequest) -> Result<ChatResponse> {
        ChatResponse::collect(self.stream_chat(request).await?).await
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
        let request = self
            .authenticate(self.client.post(self.endpoint()))
            .await?
            .header("anthropic-version", "2023-06-01")
            .json(&body);

        stream::spawn_anthropic_stream(tx, request, call_start, tool_names);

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
