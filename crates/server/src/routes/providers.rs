use std::time::Instant;

use crate::provider_profiles::{
    available_profiles, finish_oauth_sign_in, get_oauth_profile, load_profile_catalog,
    sync_openrouter_profile, validate_base_url, MODEL_SOURCE_HEADER, OAUTH_PENDING_TTL,
    REMOTE_VERIFIED_HEADER,
};
use crate::state::AppState;
use crate::state::{OAuthOutcome, PendingOAuthSession};
use axum::{
    extract::{Path, Query, State},
    http::HeaderValue,
    response::{IntoResponse, Response},
    Json,
};
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    models::{Message, Role},
    AppConfig, AppError, CredentialsConfig, Result,
};
use rushdino_providers::types::{ChatRequest, ModelInfo, ThinkingLevel};
use rushdino_providers::ProviderService;
use serde::{Deserialize, Serialize};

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

pub use rushdino_common::config::NewProfile as CreateProfileRequest;

#[derive(Debug, Deserialize)]
pub struct UpdateProfileRequest {
    pub name: String,
    pub auth_method: AuthMethod,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct StartOAuthResponse {
    pub session_id: String,
    pub auth_url: String,
    /// Whether RushDino receives the provider's redirect itself, so nothing needs pasting.
    pub callback_listening: bool,
}

#[derive(Debug, Deserialize)]
pub struct OAuthStatusQuery {
    pub session_id: String,
}

#[derive(Debug, Serialize)]
pub struct OAuthStatusResponse {
    /// `waiting`, `connected`, `failed` or `expired`.
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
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

#[derive(Debug, Deserialize)]
pub struct CompleteOAuthRequest {
    pub session_id: String,
    pub redirect_url: String,
}

pub async fn list_profiles(State(state): State<AppState>) -> Result<Json<Vec<ProviderProfile>>> {
    let config = AppConfig::load_from_path(&state.config_path)?;
    let credentials = CredentialsConfig::load_from_path(&state.credentials_path)?;
    Ok(Json(available_profiles(&config, &credentials)))
}

pub async fn create_profile(
    State(state): State<AppState>,
    Json(payload): Json<CreateProfileRequest>,
) -> Result<Json<ProviderProfile>> {
    tracing::info!("POST /api/profiles - creating profile: {}", payload.name);
    validate_create_profile_request(&payload)?;
    let config_guard = state.runtime.config_write_lock.lock().await;
    let config_file_guard = state.runtime.lock_config_file().await?;
    let mut config = AppConfig::load_from_path(&state.config_path)?;
    let mut credentials = CredentialsConfig::load_from_path(&state.credentials_path)?;

    let profile = payload.add_to(
        uuid::Uuid::new_v4().to_string(),
        &mut config,
        &mut credentials,
    );

    validate_base_url(&profile)?;

    // Explicitly adding the first OpenAI connection also admits custom endpoints to Main.
    if profile.provider_kind == Provider::OpenAI
        && config.chat_model_choice.is_none()
        && !config
            .profiles
            .iter()
            .any(|other| other.id != profile.id && other.provider_kind == Provider::OpenAI)
    {
        config.chat_model_choice = Some(rushdino_common::config::ChatModelChoice {
            profile_id: profile.id.clone(),
            model: crate::provider_runtime::DEFAULT_MAIN_MODEL.to_owned(),
        });
    }

    config.save_to_path(&state.config_path)?;
    credentials.save_to_path(&state.credentials_path)?;
    drop(config_file_guard);
    drop(config_guard);

    // Refresh engine with new config
    let _ = crate::refresh_engine_provider(&state).await;

    sync_openrouter_profile(&state, &profile);

    Ok(Json(profile))
}

fn validate_create_profile_request(payload: &CreateProfileRequest) -> Result<()> {
    payload.validate()
}

pub async fn update_profile(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(payload): Json<UpdateProfileRequest>,
) -> Result<Json<ProviderProfile>> {
    let config_guard = state.runtime.config_write_lock.lock().await;
    let config_file_guard = state.runtime.lock_config_file().await?;
    let mut config = AppConfig::load_from_path(&state.config_path)?;
    let mut credentials = CredentialsConfig::load_from_path(&state.credentials_path)?;

    let profile = config
        .profiles
        .iter_mut()
        .find(|p| p.id == id)
        .ok_or_else(|| AppError::Validation(format!("Profile not found: {}", id)))?;

    let key_only = match profile.provider_kind {
        Provider::OpenRouter => Some("OpenRouter"),
        Provider::OpenCode => Some("OpenCode"),
        Provider::Vercel => Some("Vercel AI Gateway"),
        _ => None,
    };
    if let Some(name) = key_only.filter(|_| payload.auth_method != AuthMethod::ApiKey) {
        return Err(AppError::Validation(format!(
            "{name} requires API-key authentication"
        )));
    }

    profile.name = payload.name;
    profile.auth_method = payload.auth_method;
    profile.base_url = payload.base_url;

    if let Some(api_key) = payload.api_key {
        let mut secrets = credentials.profiles.entry(id.clone()).or_default().clone();
        if api_key.is_empty() {
            secrets.api_key = None;
        } else {
            secrets.api_key = Some(api_key);
        }
        credentials.profiles.insert(id.clone(), secrets);
    }

    let updated_profile = profile.clone();

    validate_base_url(&updated_profile)?;

    config.save_to_path(&state.config_path)?;
    credentials.save_to_path(&state.credentials_path)?;
    drop(config_file_guard);
    drop(config_guard);

    // Refresh engine with new config
    let _ = crate::refresh_engine_provider(&state).await;

    crate::provider_connections::clear(&config.data_dir, &updated_profile.id).await;
    sync_openrouter_profile(&state, &updated_profile);

    Ok(Json(updated_profile))
}

pub async fn connect_profile_oauth_start(
    State(state): State<AppState>,
    Path(profile_id): Path<String>,
) -> Result<Json<StartOAuthResponse>> {
    let config = AppConfig::load_from_path(&state.config_path)?;
    let profile = get_oauth_profile(&config, &profile_id)?;
    let login = rushdino_auth::start(&profile.provider_kind)?;
    let session_id = uuid::Uuid::new_v4().to_string();
    let auth_url = login.auth_url.clone();
    state
        .pending_oauth
        .insert(
            session_id.clone(),
            PendingOAuthSession::from_login(profile.id.clone(), login, Instant::now()),
        )
        .await;

    let callback_listening = match rushdino_auth::local_callback(&profile.provider_kind) {
        Some((port, path)) => {
            state
                .oauth_callback
                .ensure_listening(&state, port, path, OAUTH_PENDING_TTL)
                .await
        }
        None => false,
    };

    Ok(Json(StartOAuthResponse {
        session_id,
        auth_url,
        callback_listening,
    }))
}

pub async fn connect_profile_oauth_complete(
    State(state): State<AppState>,
    Path(profile_id): Path<String>,
    Json(payload): Json<CompleteOAuthRequest>,
) -> Result<Json<serde_json::Value>> {
    let pending = state
        .pending_oauth
        .get(&payload.session_id)
        .await
        .ok_or_else(|| {
            AppError::Validation("OAuth session expired or was not found. Start again.".into())
        })?;
    if pending.profile_id != profile_id {
        return Err(AppError::Validation(
            "OAuth session does not match the selected profile. Start again.".into(),
        ));
    }
    finish_oauth_sign_in(&state, &payload.session_id, &payload.redirect_url).await?;
    Ok(Json(serde_json::json!({ "status": "connected" })))
}

pub async fn connect_profile_oauth_status(
    State(state): State<AppState>,
    Path(profile_id): Path<String>,
    Query(query): Query<OAuthStatusQuery>,
) -> Result<Json<OAuthStatusResponse>> {
    if let Some(pending) = state.pending_oauth.get(&query.session_id).await {
        if pending.profile_id != profile_id {
            return Err(AppError::NotFound("OAuth session not found".into()));
        }
        return Ok(Json(OAuthStatusResponse {
            status: "waiting",
            message: None,
        }));
    }
    Ok(Json(
        match state.pending_oauth.outcome(&query.session_id).await {
            Some(OAuthOutcome::Connected) => OAuthStatusResponse {
                status: "connected",
                message: None,
            },
            Some(OAuthOutcome::Failed(message)) => OAuthStatusResponse {
                status: "failed",
                message: Some(message),
            },
            None => OAuthStatusResponse {
                status: "expired",
                message: None,
            },
        },
    ))
}

pub async fn delete_profile(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let config_guard = state.runtime.config_write_lock.lock().await;
    let config_file_guard = state.runtime.lock_config_file().await?;
    let mut config = AppConfig::load_from_path(&state.config_path)?;
    let mut credentials = CredentialsConfig::load_from_path(&state.credentials_path)?;

    config.fallback_profile_ids.retain(|fid| fid != &id);
    config.profiles.retain(|p| p.id != id);
    if config
        .chat_model_choice
        .as_ref()
        .is_some_and(|choice| choice.profile_id == id)
    {
        config.chat_model_choice = None;
    }
    credentials.profiles.remove(&id);

    config.save_to_path(&state.config_path)?;
    credentials.save_to_path(&state.credentials_path)?;
    drop(config_file_guard);
    drop(config_guard);
    crate::provider_connections::clear(&config.data_dir, &id).await;

    // Refresh engine with new config
    let _ = crate::refresh_engine_provider(&state).await;

    Ok(Json(serde_json::json!({ "status": "deleted" })))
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
    let profile_id_for_resolution = profile_id.clone();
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
            crate::provider_runtime::resolve_profile_provider(
                &config,
                &mut credentials,
                &state.credentials_path,
                &profile_id_for_resolution,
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
