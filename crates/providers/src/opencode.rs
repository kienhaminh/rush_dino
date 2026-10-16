//! OpenCode Zen and OpenCode Go: one API key, each model served over the wire API its
//! upstream speaks. Every request is routed by the model it names.
mod models;

use tokio::sync::mpsc;

use rushdino_common::{AppError, Result};

use crate::anthropic::AnthropicProvider;
use crate::openai::completions::{CompletionsProvider, CompletionsStreamOptions};
use crate::openai::responses::{ResponsesProvider, ResponsesStreamOptions};
use crate::types::{AnthropicAuth, ChatChunk, ChatRequest, ChatResponse, ModelInfo};

pub const DEFAULT_BASE_URL: &str = "https://opencode.ai/inference";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OpenCodeApi {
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

impl OpenCodePlan {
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
        })
        .collect()
}

#[derive(Clone)]
pub struct OpenCodeProvider {
    plan: OpenCodePlan,
    default_model: String,
    completions: CompletionsProvider,
    responses: ResponsesProvider,
    messages: AnthropicProvider,
}

impl OpenCodeProvider {
    pub fn new(base_url: Option<&str>, model: String, api_key: String) -> Result<Self> {
        let (base, plan) = resolve_base_url(base_url)?;
        let model = model.trim().to_owned();
        let default = lookup(plan, &model)?;
        let api_key = api_key.trim().to_owned();
        let openai_base = format!("{base}/openai/v1");
        Ok(Self {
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
                default.reasoning,
            ),
            messages: AnthropicProvider::new(model.clone(), AnthropicAuth::ApiKey { api_key })
                .with_base_url(Some(format!("{base}/anthropic"))),
            default_model: model,
        })
    }

    pub fn plan(&self) -> OpenCodePlan {
        self.plan
    }

    pub fn model(&self) -> &str {
        &self.default_model
    }

    /// Whether `model` is served by this profile's plan over a supported API.
    pub fn check_model(&self, model: &str) -> std::result::Result<(), String> {
        lookup(self.plan, model)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    fn api_for(&self, request: &ChatRequest) -> Result<OpenCodeApi> {
        let model = request.model.as_deref().unwrap_or(&self.default_model);
        Ok(lookup(self.plan, model)?.api)
    }

    pub async fn chat(&self, request: ChatRequest) -> Result<ChatResponse> {
        match self.api_for(&request)? {
            OpenCodeApi::ChatCompletions => self.completions.chat(request).await,
            OpenCodeApi::Responses => self.responses.chat(request).await,
            OpenCodeApi::Messages => self.messages.chat(request).await,
        }
    }

    pub async fn stream_chat(&self, request: ChatRequest) -> Result<mpsc::Receiver<ChatChunk>> {
        match self.api_for(&request)? {
            OpenCodeApi::ChatCompletions => {
                let reasoning_effort = request
                    .thinking_level
                    .as_ref()
                    .and_then(|level| level.openai_reasoning_effort())
                    .map(str::to_owned);
                self.completions
                    .stream_chat(
                        request,
                        CompletionsStreamOptions {
                            reasoning_effort,
                            ..Default::default()
                        },
                    )
                    .await
            }
            OpenCodeApi::Responses => {
                self.responses
                    .stream_chat(request, ResponsesStreamOptions::default())
                    .await
            }
            OpenCodeApi::Messages => self.messages.stream_chat(request).await,
        }
    }
}

fn lookup(plan: OpenCodePlan, model: &str) -> Result<&'static OpenCodeModel> {
    plan.models()
        .iter()
        .find(|entry| entry.id == model)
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
