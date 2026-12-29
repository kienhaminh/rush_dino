//! OpenCode Zen and OpenCode Go: one API key, each model served over the wire API its
//! upstream speaks. Every request is routed by the model it names.
mod models;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use rushdino_common::{AppError, Result};

use crate::anthropic::AnthropicProvider;
use crate::openai::completions::{CompletionsProvider, CompletionsStreamOptions};
use crate::openai::responses::{ResponsesProvider, ResponsesStreamOptions};
use crate::types::{AnthropicAuth, ChatChunk, ChatRequest, ChatResponse, ModelInfo};

pub const DEFAULT_BASE_URL: &str = "https://opencode.ai/inference";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenCodeApi {
    ChatCompletions,
    Responses,
    Messages,
}

pub(crate) struct OpenCodeModel {
    id: &'static str,
    name: &'static str,
    api: OpenCodeApi,
    context_window: u32,
    reasoning: bool,
}

/// Zen bills per token; Go is a flat subscription with included usage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenCodePlan {
    Zen,
    Go,
}

impl OpenCodeApi {
    /// The wire API for a models.dev `provider.npm` package, if RushDino speaks it.
    pub fn from_npm(package: &str) -> Option<Self> {
        match package {
            "@ai-sdk/openai-compatible" | "@ai-sdk/mistral" => Some(Self::ChatCompletions),
            "@ai-sdk/openai" => Some(Self::Responses),
            "@ai-sdk/anthropic" => Some(Self::Messages),
            _ => None,
        }
    }
}

impl OpenCodePlan {
    /// The models.dev provider id holding this plan's models.
    pub fn models_dev_id(self) -> &'static str {
        match self {
            OpenCodePlan::Zen => "opencode",
            OpenCodePlan::Go => "opencode-go",
        }
    }

    /// The bundled wire API for `model`, when the snapshot lists it.
    pub fn bundled_api(self, model: &str) -> Option<OpenCodeApi> {
        self.models()
            .iter()
            .find(|entry| entry.id == model)
            .map(|entry| entry.api)
    }

    fn models(self) -> &'static [OpenCodeModel] {
        match self {
            OpenCodePlan::Zen => models::ZEN_MODELS,
            OpenCodePlan::Go => models::GO_MODELS,
        }
    }
}

/// Normalized base URL and the plan it addresses. Go lives under `<base>/go`.
pub fn resolve_base_url(base_url: Option<&str>) -> Result<(String, OpenCodePlan)> {
    let raw = base_url
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(DEFAULT_BASE_URL)
        .trim_end_matches('/');
    let url = reqwest::Url::parse(raw)
        .map_err(|_| AppError::Validation("Invalid OpenCode base URL".into()))?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(AppError::Validation(
            "OpenCode base URL must be an HTTP URL without credentials, query or fragment".into(),
        ));
    }
    let plan = if raw.ends_with("/go") {
        OpenCodePlan::Go
    } else {
        OpenCodePlan::Zen
    };
    Ok((raw.to_owned(), plan))
}

/// Whether an OpenCode model is free per token under `plan`.
pub fn infer_is_free(plan: OpenCodePlan, id: &str) -> bool {
    if plan == OpenCodePlan::Go {
        return false;
    }
    let bare = id.strip_prefix("opencode/").unwrap_or(id);
    rushdino_common::pricing::is_free_for_provider("opencode", bare)
        .unwrap_or_else(|| bare.ends_with("-free") || bare.ends_with(":free"))
}

/// The models a plan serves, for the model picker.
pub fn catalog(base_url: Option<&str>) -> Vec<ModelInfo> {
    let plan = resolve_base_url(base_url).map_or(OpenCodePlan::Zen, |(_, plan)| plan);
    plan.models()
        .iter()
        .map(|model| ModelInfo {
            id: model.id.to_owned(),
            name: Some(model.name.to_owned()),
            description: None,
            context_window: (model.context_window > 0).then_some(model.context_window),
            is_reasoning: Some(model.reasoning),
            openrouter: None,
            is_free: Some(infer_is_free(plan, model.id)),
            released_at: None,
        })
        .collect()
}

#[derive(Clone)]
pub struct OpenCodeProvider {
    base_url: String,
    plan: OpenCodePlan,
    routes: BTreeMap<String, OpenCodeApi>,
    default_model: String,
    completions: CompletionsProvider,
    responses: ResponsesProvider,
    messages: AnthropicProvider,
}

impl OpenCodeProvider {
    pub fn new(
        base_url: Option<&str>,
        model: String,
        api_key: String,
        routes: BTreeMap<String, OpenCodeApi>,
    ) -> Result<Self> {
        let (base, plan) = resolve_base_url(base_url)?;
        let model = model.trim().to_owned();
        lookup(plan, &routes, &model)?;
        let reasoning = plan
            .models()
            .iter()
            .find(|entry| entry.id == model)
            .is_some_and(|entry| entry.reasoning);
        let api_key = api_key.trim().to_owned();
        let openai_base = format!("{base}/openai/v1");
        Ok(Self {
            base_url: base.clone(),
            plan,
            completions: CompletionsProvider::new(
                openai_base.clone(),
                model.clone(),
                Some(api_key.clone()),
                Some("opencode".to_owned()),
            ),
            responses: ResponsesProvider::new(
                openai_base,
                model.clone(),
                Some(api_key.clone()),
                Some("opencode".to_owned()),
                reasoning,
            ),
            messages: AnthropicProvider::new(model.clone(), AnthropicAuth::ApiKey { api_key })
                .with_base_url(Some(format!("{base}/anthropic"))),
            default_model: model,
            routes,
        })
    }

    pub fn model(&self) -> &str {
        &self.default_model
    }

    pub fn has_custom_endpoint(&self) -> bool {
        !self.base_url.eq_ignore_ascii_case(DEFAULT_BASE_URL)
            && !self
                .base_url
                .eq_ignore_ascii_case("https://opencode.ai/inference/go")
    }

    pub fn supports_native_pdf(&self) -> bool {
        matches!(
            lookup(self.plan, &self.routes, &self.default_model),
            Ok(OpenCodeApi::Messages | OpenCodeApi::Responses)
        )
    }

    fn api_for(&self, request: &ChatRequest) -> Result<OpenCodeApi> {
        let model = request.model.as_deref().unwrap_or(&self.default_model);
        lookup(self.plan, &self.routes, model)
    }

    pub async fn chat(&self, request: ChatRequest) -> Result<ChatResponse> {
        match self.api_for(&request)? {
            OpenCodeApi::ChatCompletions => self.completions.chat(request).await,
            OpenCodeApi::Responses => self.responses.chat(request).await,
            OpenCodeApi::Messages => self.messages.chat(request).await,
        }
    }

    pub async fn stream_chat(&self, request: ChatRequest) -> Result<mpsc::Receiver<ChatChunk>> {
        let reasoning_effort = request
            .thinking_level
            .as_ref()
            .and_then(|level| level.openai_reasoning_effort())
            .map(str::to_owned);
        match self.api_for(&request)? {
            OpenCodeApi::ChatCompletions => {
                self.completions
                    .stream_chat(request, CompletionsStreamOptions { reasoning_effort })
                    .await
            }
            OpenCodeApi::Responses => {
                self.responses
                    .stream_chat(request, ResponsesStreamOptions { reasoning_effort })
                    .await
            }
            OpenCodeApi::Messages => self.messages.stream_chat(request).await,
        }
    }
}

fn lookup(
    plan: OpenCodePlan,
    routes: &BTreeMap<String, OpenCodeApi>,
    model: &str,
) -> Result<OpenCodeApi> {
    routes
        .get(model)
        .copied()
        .or_else(|| plan.bundled_api(model))
        .ok_or_else(|| {
            let plan = match plan {
                OpenCodePlan::Zen => "OpenCode Zen",
                OpenCodePlan::Go => "OpenCode Go",
            };
            AppError::Validation(format!(
                "Model '{model}' is not available on {plan} over a supported API"
            ))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ThinkingLevel;
    use rushdino_common::models::{Message, Role};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn responses_stream_chat_forwards_thinking_level() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut raw = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                let n = socket.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&raw);
                if let Some(end) = text.find("\r\n\r\n") {
                    let len: usize = text[..end]
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse().unwrap())
                        })
                        .unwrap_or(0);
                    if raw.len() >= end + 4 + len {
                        break;
                    }
                }
            }
            socket
                .write_all(b"HTTP/1.1 500 Internal Server Error\r\ncontent-length: 0\r\n\r\n")
                .await
                .unwrap();
            String::from_utf8_lossy(&raw).to_string()
        });

        let provider = OpenCodeProvider::new(
            Some(&format!("http://{addr}/inference")),
            "gpt-5.5".into(),
            "opencode-key".into(),
            BTreeMap::new(),
        )
        .unwrap();
        let mut rx = provider
            .stream_chat(ChatRequest {
                messages: vec![Message::new("u", Role::User, "hi")],
                tools: None,
                temperature: None,
                max_tokens: None,
                model: None,
                thinking_level: Some(ThinkingLevel::High),
                prompt_cache_key: None,
                system_layers: None,
                mcp_bridge: None,
                cli_sandbox: Default::default(),
                tools_off: false,
            })
            .await
            .unwrap();
        while rx.recv().await.is_some() {}
        let raw = server.await.unwrap();
        let body = raw.split_once("\r\n\r\n").unwrap().1;
        let payload: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(payload["reasoning"]["effort"], "high");
    }

    #[test]
    fn shared_ids_keep_plan_specific_transports() {
        for id in ["minimax-m3", "qwen3.8-max"] {
            assert_eq!(
                OpenCodePlan::Go.bundled_api(id),
                Some(OpenCodeApi::Messages)
            );
            assert_eq!(
                OpenCodePlan::Zen.bundled_api(id),
                Some(OpenCodeApi::ChatCompletions)
            );
        }
    }

    #[test]
    fn zen_and_go_catalogs_mark_free_models_accurately() {
        let zen = catalog(None);
        let big_pickle = zen
            .iter()
            .find(|m| m.id == "big-pickle")
            .expect("big-pickle");
        assert_eq!(big_pickle.is_free, Some(true));
        let cat_jam = zen
            .iter()
            .find(|m| m.id == "cat-jam-free")
            .expect("cat-jam-free");
        assert_eq!(cat_jam.is_free, Some(true));
        let opus = zen
            .iter()
            .find(|m| m.id == "claude-opus-4-6")
            .expect("claude-opus-4-6");
        assert_eq!(opus.is_free, Some(false));

        let go = catalog(Some("https://opencode.ai/inference/go"));
        assert!(!go.is_empty());
        assert!(go.iter().all(|m| m.is_free == Some(false)));
    }
}
