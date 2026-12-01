mod oauth;
mod profiles;

use axum::{
    extract::{Path, State},
    http::HeaderValue,
    response::{IntoResponse, Response},
    Json,
};
use rushdino_common::{
    config::{Provider, ProviderProfile},
    models::{Message, Role},
    AppConfig, AppError, CredentialsConfig, Result,
};
use rushdino_providers::types::{ChatRequest, ModelInfo, ThinkingLevel};
use rushdino_providers::ProviderService;
use serde::Serialize;

use crate::provider_profiles::{load_profile_catalog, MODEL_SOURCE_HEADER, REMOTE_VERIFIED_HEADER};
use crate::state::AppState;

pub use oauth::{
    connect_profile_oauth_complete, connect_profile_oauth_start, connect_profile_oauth_status,
    CompleteOAuthRequest, OAuthStatusQuery, OAuthStatusResponse, StartOAuthResponse,
};
pub use profiles::{
    create_profile, delete_profile, list_profiles, update_profile, CreateProfileRequest,
    UpdateProfileRequest,
};

#[cfg(test)]
use profiles::validate_create_profile_request;

const CONNECTION_TEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);
/// Room for reasoning models, which spend tokens thinking before any text.
const CONNECTION_TEST_MAX_TOKENS: u32 = 1024;
const CONNECTION_TEST_MAX_OUTPUT_BYTES: usize = 1024;
const CONNECTION_TEST_SYSTEM_PROMPT: &str = "This is a connection test. Reply briefly.";
const CONNECTION_TEST_PROMPT: &str = "Reply with OK.";
const CONNECTION_TEST_UNEXPECTED_REPLY: &str =
    "The provider answered, but not with a short text reply. Check the chosen model.";
const CONNECTION_TEST_TIMED_OUT: &str =
    "Connection test timed out. Check the provider endpoint and try again.";

/// Why a connection test failed after the provider was reached or could not be.
enum ConnectionTestError {
    App(AppError),
    /// The provider replied with tool calls or more output than a test allows.
    UnexpectedReply,
}

impl From<AppError> for ConnectionTestError {
    fn from(error: AppError) -> Self {
        Self::App(error)
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifyProviderResponse {
    pub ok: bool,
    pub source: String,
    pub verification: String,
    pub remote_verified: bool,
    pub message: String,
    pub model_count: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestConnectionResponse {
    pub ok: bool,
    pub message: String,
    pub remote_verified: bool,
    pub verification: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

pub async fn list_provider_models(
    State(state): State<AppState>,
    Path(profile_id): Path<String>,
) -> Result<Response> {
    let config = AppConfig::load_from_path(&state.config_path)?;
    let (profile, models) = load_profile_catalog(&config, &profile_id)?;
    if profile.provider_kind == Provider::OpenRouter {
        let result = state.openrouter_catalog.models(&profile, false).await?;
        return Ok(catalog_response(result.models, result.source, &profile));
    }
    if profile.provider_kind == Provider::OpenCode {
        let result = state.opencode_catalog.models(&profile, false).await?;
        return Ok(catalog_response(result.models, result.source, &profile));
    }
    if profile.provider_kind == Provider::Vercel {
        let result = state.vercel_catalog.models(&profile, false).await?;
        return Ok(catalog_response(result.models, result.source, &profile));
    }
    Ok(catalog_response(models, "static_catalog", &profile))
}

pub async fn verify_provider_connection(
    State(state): State<AppState>,
    Path(profile_id): Path<String>,
) -> Result<Json<VerifyProviderResponse>> {
    let config = AppConfig::load_from_path(&state.config_path)?;
    let (profile, mut models) = load_profile_catalog(&config, &profile_id)?;
    let mut source = "static_catalog";
    if profile.provider_kind == Provider::OpenRouter {
        let result = state.openrouter_catalog.models(&profile, true).await?;
        models = result.models;
        source = result.source;
    }
    if profile.provider_kind == Provider::OpenCode {
        let result = state.opencode_catalog.models(&profile, true).await?;
        models = result.models;
        source = result.source;
    }
    if profile.provider_kind == Provider::Vercel {
        let result = state.vercel_catalog.models(&profile, true).await?;
        models = result.models;
        source = result.source;
    }

    Ok(Json(VerifyProviderResponse {
        // `ok` remains false for compatibility with callers that used it as a
        // readiness signal. Loading a local catalog does not verify a provider.
        ok: false,
        source: source.to_owned(),
        verification: "not_performed".to_owned(),
        remote_verified: false,
        message: if profile.provider_kind == Provider::OpenRouter {
            "OpenRouter model catalog is available. Catalog sync does not verify API-key validity or inference readiness."
        } else if profile.provider_kind == Provider::Vercel {
            "Vercel AI Gateway model catalog is available. Catalog sync does not verify API-key validity or inference readiness."
        } else {
            "The local model catalog is available. No provider request or credential validation was performed; catalog entries do not establish remote availability, account entitlement, or inference readiness."
        }.to_owned(),
        model_count: models.iter().filter(|model| visible_model(&model.id)).count(),
    }))
}

pub async fn provider_connection(
    State(state): State<AppState>,
    Path(profile_id): Path<String>,
) -> Result<Json<Option<crate::provider_connections::ConnectionCheck>>> {
    let config = AppConfig::load_from_path(&state.config_path)?;
    let (profile, _) = load_profile_catalog(&config, &profile_id)
        .map_err(|_| AppError::NotFound(format!("Profile not found: {profile_id}")))?;
    Ok(Json(
        crate::provider_connections::read(&config.data_dir, &profile).await,
    ))
}

pub async fn test_provider_connection(
    State(state): State<AppState>,
    Path(profile_id): Path<String>,
) -> Result<Json<TestConnectionResponse>> {
    let config = AppConfig::load_from_path(&state.config_path)?;
    let saved_profile = config
        .profiles
        .iter()
        .find(|profile| profile.id == profile_id)
        .cloned();
    // A legacy `openai` or `anthropic` id tests the first signed-in account of that kind.
    let (profile, is_saved_profile) = match saved_profile {
        Some(profile) => (profile, true),
        None => (
            load_profile_catalog(&config, &profile_id)
                .map(|(profile, _)| profile)
                .map_err(|_| AppError::NotFound(format!("Profile not found: {profile_id}")))?,
            false,
        ),
    };
    if is_saved_profile
        && profile.provider_kind != Provider::OpenAI
        && config.chat_model_for(&profile.id).is_none()
    {
        return Ok(Json(TestConnectionResponse {
            ok: false,
            message: "Main currently requires an OpenAI connection. Add one in Settings to start chatting."
                .to_owned(),
            remote_verified: false,
            verification: "failed".to_owned(),
            model: None,
        }));
    }
    let result = tokio::time::timeout(CONNECTION_TEST_TIMEOUT, async {
        let mut credentials =
            CredentialsConfig::load_from_path(&state.credentials_path)?.with_env_fallbacks();
        let provider_config = if is_saved_profile {
            crate::provider_runtime::provider_config_from_profile(
                &config,
                &mut credentials,
                &state.credentials_path,
                &profile,
                crate::provider_runtime::profile_model(&config, &profile)?,
            )
            .await?
        } else {
            crate::provider_runtime::resolve_selected_provider(
                &config,
                &mut credentials,
                &state.credentials_path,
                &profile_id,
                None,
            )
            .await?
            .provider_config
        };
        let provider = ProviderService::from_config(&provider_config)?;
        let model = provider.model().to_owned();
        let mut stream = provider
            .stream_chat(ChatRequest {
                messages: vec![
                    Message::new(
                        "provider-connection-test-system",
                        Role::System,
                        CONNECTION_TEST_SYSTEM_PROMPT,
                    ),
                    Message::new(
                        "provider-connection-test",
                        Role::User,
                        CONNECTION_TEST_PROMPT,
                    ),
                ],
                tools: None,
                temperature: None,
                max_tokens: Some(CONNECTION_TEST_MAX_TOKENS),
                model: None,
                thinking_level: Some(ThinkingLevel::Off),
                prompt_cache_key: None,
                system_layers: None,
            })
            .await?;
        let mut output_bytes = 0usize;
        let mut received_text = false;
        let mut completed = false;
        while let Some(chunk) = stream.recv().await {
            if let Some(error) = chunk.error {
                return Err(AppError::ProviderFailed(error).into());
            }
            if !chunk.tool_calls.is_empty() {
                return Err(ConnectionTestError::UnexpectedReply);
            }
            output_bytes = output_bytes.saturating_add(chunk.delta.len());
            if output_bytes > CONNECTION_TEST_MAX_OUTPUT_BYTES {
                return Err(ConnectionTestError::UnexpectedReply);
            }
            received_text |= !chunk.delta.trim().is_empty()
                || chunk
                    .thinking_delta
                    .as_deref()
                    .is_some_and(|thinking| !thinking.trim().is_empty());
            if chunk.done {
                completed = true;
                break;
            }
        }
        drop(stream);
        if !completed || !received_text {
            return Err(AppError::Provider(
                "provider returned no complete text for a connection test".to_owned(),
            )
            .into());
        }
        Ok::<String, ConnectionTestError>(model)
    })
    .await;

    let (ok, message, model) = match result {
        Ok(Ok(model)) => (
            true,
            "Connection successful. Provider inference was verified.".to_owned(),
            Some(model),
        ),
        Ok(Err(ConnectionTestError::UnexpectedReply)) => {
            (false, CONNECTION_TEST_UNEXPECTED_REPLY.to_owned(), None)
        }
        Ok(Err(ConnectionTestError::App(AppError::ProviderFailed(failure)))) => {
            let message = match (failure.kind, failure.http_status) {
                (rushdino_common::ProviderErrorKind::Rejected, Some(401 | 403)) => {
                    "Connection test failed. Check the profile credentials."
                }
                (rushdino_common::ProviderErrorKind::Rejected, _) => {
                    "The provider rejected the test request. Check the model and endpoint."
                }
                (rushdino_common::ProviderErrorKind::RateLimited, _) => {
                    "The provider rate limit was reached. Try again shortly."
                }
                (rushdino_common::ProviderErrorKind::Unavailable, _) => {
                    "The provider is temporarily unavailable. Try again shortly."
                }
                (rushdino_common::ProviderErrorKind::ConnectFailed, _) => {
                    "Could not reach the provider. Check the endpoint and network."
                }
                (rushdino_common::ProviderErrorKind::Timeout
                    | rushdino_common::ProviderErrorKind::FirstSignalTimeout
                    | rushdino_common::ProviderErrorKind::StreamStalled, _) => CONNECTION_TEST_TIMED_OUT,
                (rushdino_common::ProviderErrorKind::StreamError, _) => {
                    "The provider response was incomplete. Try again."
                }
                (rushdino_common::ProviderErrorKind::AccountVerificationRequired, _) => {
                    "Vercel AI Gateway needs a credit card on file before it serves requests. Add one in your Vercel dashboard, then test again."
                }
                (rushdino_common::ProviderErrorKind::FreeTierRestricted, _) => {
                    "OpenCode free models only work inside OpenCode itself. Pick a paid OpenCode Zen model, then test again."
                }
            };
            (false, message.to_owned(), None)
        }
        Ok(Err(_)) => (
            false,
            "Connection test failed. Check the profile credentials and provider settings."
                .to_owned(),
            None,
        ),
        Err(_) => (false, CONNECTION_TEST_TIMED_OUT.to_owned(), None),
    };
    crate::provider_connections::record(
        &config.data_dir,
        &profile,
        crate::provider_connections::ConnectionCheck {
            connected: ok,
            message: message.clone(),
            model: model.clone(),
            checked_at: chrono::Utc::now().timestamp_millis(),
        },
    )
    .await;
    Ok(Json(TestConnectionResponse {
        ok,
        message,
        remote_verified: ok,
        verification: if ok { "verified" } else { "failed" }.to_owned(),
        model,
    }))
}

#[derive(Serialize)]
struct CatalogModel {
    #[serde(flatten)]
    model: ModelInfo,
    reasoning_efforts: Vec<rushdino_providers::types::ThinkingLevel>,
}

fn visible_model(id: &str) -> bool {
    let name = id.rsplit('/').next().unwrap_or(id);
    let Some(prefix) = name.get(..4) else {
        return true;
    };
    if !prefix.eq_ignore_ascii_case("gpt-") {
        return true;
    }
    let version = &name[4..];
    let major_end = version.bytes().take_while(u8::is_ascii_digit).count();
    let Ok(major) = version[..major_end].parse::<u64>() else {
        return true;
    };
    if major != 5 {
        return major > 5;
    }
    let Some(minor) = version[major_end..].strip_prefix('.') else {
        return false;
    };
    let minor_end = minor.bytes().take_while(u8::is_ascii_digit).count();
    minor[..minor_end].parse::<u64>().map_or(true, |n| n >= 6)
}

fn catalog_response(
    models: Vec<ModelInfo>,
    source: &'static str,
    profile: &ProviderProfile,
) -> Response {
    let models: Vec<_> = models
        .into_iter()
        .filter(|model| visible_model(&model.id))
        .map(|model| {
            let efforts = if model.is_reasoning == Some(true) {
                rushdino_providers::catalog::reasoning_efforts(&profile.provider_kind, &model.id)
            } else {
                Vec::new()
            };
            CatalogModel {
                model,
                reasoning_efforts: efforts,
            }
        })
        .collect();
    let mut response = Json(models).into_response();
    response.headers_mut().insert(
        MODEL_SOURCE_HEADER.clone(),
        HeaderValue::from_static(source),
    );
    response.headers_mut().insert(
        REMOTE_VERIFIED_HEADER.clone(),
        HeaderValue::from_static("false"),
    );
    response
}

#[cfg(test)]
#[path = "providers_tests.rs"]
mod tests;
