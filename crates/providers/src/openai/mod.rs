pub mod codex_responses;
pub mod completions;
mod completions_body;
mod completions_stream;
pub mod responses;
pub mod responses_shared;

use tokio::sync::mpsc;

use rushdino_common::Result;

use crate::types::{ChatChunk, ChatRequest, ChatResponse, OpenAIAuth};

use codex_responses::CodexResponsesProvider;
#[cfg(feature = "test-support")]
use completions::{CompletionsProvider, CompletionsStreamOptions};
#[cfg(feature = "test-support")]
use responses::{ResponsesProvider, ResponsesStreamOptions};

/// Internal routing backend for OpenAI requests.
#[derive(Clone)]
enum OpenAIBackend {
    /// Codex OAuth token — routes to `https://chatgpt.com/backend-api/codex/responses`.
    Codex(CodexResponsesProvider),
    /// A loopback OpenAI-compatible mock standing in for a signed-in account in tests.
    #[cfg(feature = "test-support")]
    TestMock {
        completions: CompletionsProvider,
        responses: ResponsesProvider,
    },
}

#[derive(Clone)]
pub struct OpenAIHybridProvider {
    backend: OpenAIBackend,
    default_model: String,
}

impl OpenAIHybridProvider {
    pub fn new(base_url: String, model: String, auth: OpenAIAuth) -> Self {
        let model = model.trim().to_owned();
        match auth {
            OpenAIAuth::Codex { access_token } => {
                #[cfg(feature = "test-support")]
                if rushdino_common::config::is_loopback_url(&base_url) {
                    return Self::test_mock(base_url, model, access_token);
                }
                #[cfg(not(feature = "test-support"))]
                let _ = base_url;
                Self {
                    backend: OpenAIBackend::Codex(CodexResponsesProvider::new(
                        model.clone(),
                        access_token,
                    )),
                    default_model: model,
                }
            }
        }
    }

    #[cfg(feature = "test-support")]
    fn test_mock(base_url: String, model: String, token: String) -> Self {
        let base_url = base_url.trim().to_owned();
        let provider_hint = Some("openai".to_owned());
        let is_reasoning_model = model.starts_with("gpt-5")
            || model.starts_with("gpt-6")
            || model.starts_with('o')
            || model.contains("pro")
            || model.contains("reason");
        Self {
            backend: OpenAIBackend::TestMock {
                completions: CompletionsProvider::new(
                    base_url.clone(),
                    model.clone(),
                    Some(token.clone()),
                    provider_hint.clone(),
                ),
                responses: ResponsesProvider::new(
                    base_url,
                    model.clone(),
                    Some(token),
                    provider_hint,
                    is_reasoning_model,
                ),
            },
            default_model: model,
        }
    }

    pub fn is_codex(&self) -> bool {
        matches!(self.backend, OpenAIBackend::Codex(_))
    }

    #[cfg(feature = "test-support")]
    fn use_responses_for_model(model: &str) -> bool {
        let model = model.trim();
        model.starts_with("gpt-5")
            || model.starts_with("gpt-6")
            || model.starts_with('o')
            || model.contains("codex")
    }

    pub async fn chat(&self, request: ChatRequest) -> Result<ChatResponse> {
        match &self.backend {
            OpenAIBackend::Codex(p) => p.chat(request).await,
            #[cfg(feature = "test-support")]
            OpenAIBackend::TestMock {
                completions,
                responses,
            } => {
                let model = request
                    .model
                    .as_deref()
                    .unwrap_or(self.default_model.as_str());
                if Self::use_responses_for_model(model) {
                    responses.chat(request).await
                } else {
                    completions.chat(request).await
                }
            }
        }
    }

    pub async fn stream_chat(&self, request: ChatRequest) -> Result<mpsc::Receiver<ChatChunk>> {
        match &self.backend {
            OpenAIBackend::Codex(p) => p.stream_chat(request).await,
            #[cfg(feature = "test-support")]
            OpenAIBackend::TestMock {
                completions,
                responses,
            } => {
                let model = request
                    .model
                    .as_deref()
                    .unwrap_or(self.default_model.as_str());
                let reasoning_effort = request
                    .thinking_level
                    .as_ref()
                    .and_then(|level| level.openai_reasoning_effort())
                    .map(str::to_owned);
                if Self::use_responses_for_model(model) {
                    responses
                        .stream_chat(request, ResponsesStreamOptions { reasoning_effort })
                        .await
                } else {
                    completions
                        .stream_chat(request, CompletionsStreamOptions { reasoning_effort })
                        .await
                }
            }
        }
    }

    pub fn model(&self) -> &str {
        self.default_model.as_str()
    }
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
