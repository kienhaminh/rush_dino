use std::time::{Duration, Instant};

use crate::state::AppState;
use crate::state::{PendingOAuthSession, PendingOAuthStore};
use axum::{
    extract::{Path, State},
    http::{header::HeaderName, HeaderValue},
    response::{IntoResponse, Response},
    Json,
};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, AppError, CredentialsConfig, Result,
};
use rushdino_providers::types::ModelInfo;
use serde::{Deserialize, Serialize};

const OAUTH_PENDING_TTL: Duration = Duration::from_secs(300);

#[derive(Debug, Deserialize)]
pub struct CreateProfileRequest {
    pub name: String,
    pub provider_kind: Provider,
    pub auth_method: AuthMethod,
    pub default_model: String,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateProfileRequest {
    pub name: String,
    pub auth_method: AuthMethod,
    pub default_model: String,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct StartOAuthResponse {
    pub session_id: String,
    pub auth_url: String,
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

pub(crate) const MODEL_SOURCE_HEADER: HeaderName =
    HeaderName::from_static("x-rushdino-model-source");
pub(crate) const REMOTE_VERIFIED_HEADER: HeaderName =
    HeaderName::from_static("x-rushdino-remote-verified");

#[derive(Debug, Deserialize)]
pub struct CompleteOAuthRequest {
    pub session_id: String,
    pub redirect_url: String,
}

fn profile_supports_oauth_connect(profile: &ProviderProfile) -> bool {
    profile.auth_method == AuthMethod::OAuth
        && matches!(
            profile.provider_kind,
            Provider::OpenAI | Provider::Anthropic
        )
}

pub async fn list_profiles(State(state): State<AppState>) -> Result<Json<Vec<ProviderProfile>>> {
    let config = AppConfig::load_from_path(&state.config_path)?;
    let credentials = CredentialsConfig::load_from_path(&state.credentials_path)?;
    let mut profiles = config.profiles.clone();

    if !profiles.iter().any(|profile| profile.id == "openai")
        && (credentials.effective_openai_key().is_some()
            || credentials.effective_openai_oauth().is_some())
    {
        profiles.push(ProviderProfile {
            id: "openai".to_owned(),
            name: "OpenAI".to_owned(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::ApiKey,
            default_model: config.openai.model.clone(),
            base_url: None,
        });
    }

    if !profiles.iter().any(|profile| profile.id == "anthropic")
        && (credentials.effective_anthropic_key().is_some()
            || credentials.effective_anthropic_oauth().is_some())
    {
        profiles.push(ProviderProfile {
            id: "anthropic".to_owned(),
            name: "Anthropic".to_owned(),
            provider_kind: Provider::Anthropic,
            auth_method: AuthMethod::ApiKey,
            default_model: config.anthropic.model.clone(),
            base_url: None,
        });
    }

    if config.profiles.is_empty() && !config.ollama.base_url.trim().is_empty() {
        profiles.push(ProviderProfile {
            id: "ollama".to_owned(),
            name: "Ollama".to_owned(),
            provider_kind: Provider::Ollama,
            auth_method: AuthMethod::None,
            default_model: config.ollama.model.clone(),
            base_url: Some(config.ollama.base_url.clone()),
        });
    }

    Ok(Json(profiles))
}

pub async fn create_profile(
    State(state): State<AppState>,
    Json(payload): Json<CreateProfileRequest>,
) -> Result<Json<ProviderProfile>> {
    tracing::info!("POST /api/profiles - creating profile: {}", payload.name);
    validate_create_profile_request(&payload)?;
    let mut config = AppConfig::load_from_path(&state.config_path)?;
    let mut credentials = CredentialsConfig::load_from_path(&state.credentials_path)?;

    let id = uuid::Uuid::new_v4().to_string();

    let profile = ProviderProfile {
        id: id.clone(),
        name: payload.name,
        provider_kind: payload.provider_kind,
        auth_method: payload.auth_method,
        default_model: payload.default_model,
        base_url: payload.base_url,
    };

    if profile.provider_kind == Provider::OpenRouter {
        crate::openrouter_catalog::base_url(&profile)?;
    }

    config.profiles.push(profile.clone());
    if config.default_profile_id.is_none() {
        config.default_profile_id = Some(id.clone());
    }

    if let Some(api_key) = payload.api_key {
        let secrets = ProfileSecrets {
            api_key: Some(api_key),
            ..Default::default()
        };
        credentials.profiles.insert(id.clone(), secrets);
    }

    config.save_to_path(&state.config_path)?;
    credentials.save_to_path(&state.credentials_path)?;

    // Refresh engine with new config
    let _ = crate::refresh_engine_provider(&state).await;

    sync_openrouter_profile(&state, &profile);

    Ok(Json(profile))
}

fn validate_create_profile_request(payload: &CreateProfileRequest) -> Result<()> {
    if payload.default_model.trim().is_empty() {
        return Err(AppError::Validation("default_model is required".to_owned()));
    }

    match payload.provider_kind {
        Provider::OpenRouter => {
            if payload.auth_method != AuthMethod::ApiKey
                || payload
                    .api_key
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("")
                    .is_empty()
            {
                return Err(AppError::Validation(
                    "OpenRouter requires an API key".into(),
                ));
            }
        }
        Provider::Ollama => {
            if payload.auth_method == AuthMethod::OAuth {
                return Err(AppError::Validation(
                    "ollama profiles do not support OAuth".to_owned(),
                ));
            }
        }
        Provider::OpenAI | Provider::Anthropic => match payload.auth_method {
            AuthMethod::ApiKey => {
                let api_key = payload.api_key.as_deref().map(str::trim).unwrap_or("");
                if api_key.is_empty() {
                    return Err(AppError::Validation(
                        "API key is required for API-key profiles".to_owned(),
                    ));
                }
            }
            AuthMethod::OAuth => {}
            AuthMethod::None => {
                return Err(AppError::Validation(
                    "provider profiles must use API key or OAuth authentication".to_owned(),
                ));
            }
        },
    }

    Ok(())
}

pub async fn update_profile(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(payload): Json<UpdateProfileRequest>,
) -> Result<Json<ProviderProfile>> {
    let mut config = AppConfig::load_from_path(&state.config_path)?;
    let mut credentials = CredentialsConfig::load_from_path(&state.credentials_path)?;

    let profile = config
        .profiles
        .iter_mut()
        .find(|p| p.id == id)
        .ok_or_else(|| AppError::Validation(format!("Profile not found: {}", id)))?;

    if profile.provider_kind == Provider::OpenRouter && payload.auth_method != AuthMethod::ApiKey {
        return Err(AppError::Validation(
            "OpenRouter requires API-key authentication".into(),
        ));
    }
    if payload.default_model.trim().is_empty() {
        return Err(AppError::Validation("default_model is required".into()));
    }

    profile.name = payload.name;
    profile.auth_method = payload.auth_method;
    profile.default_model = payload.default_model;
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

    if updated_profile.provider_kind == Provider::OpenRouter {
        crate::openrouter_catalog::base_url(&updated_profile)?;
    }

    config.save_to_path(&state.config_path)?;
    credentials.save_to_path(&state.credentials_path)?;

    // Refresh engine with new config
    let _ = crate::refresh_engine_provider(&state).await;

    sync_openrouter_profile(&state, &updated_profile);

    Ok(Json(updated_profile))
}

fn sync_openrouter_profile(state: &AppState, profile: &ProviderProfile) {
    if profile.provider_kind == Provider::OpenRouter {
        let catalog = state.openrouter_catalog.clone();
        let profile = profile.clone();
        tokio::spawn(async move {
            let _ = catalog.models(&profile, false).await;
        });
    }
}

fn get_oauth_profile(config: &AppConfig, profile_id: &str) -> Result<ProviderProfile> {
    let profile = config
        .profiles
        .iter()
        .find(|p| p.id == profile_id)
        .cloned()
        .ok_or_else(|| AppError::Validation(format!("Profile not found: {}", profile_id)))?;

    if !profile_supports_oauth_connect(&profile) {
        return Err(AppError::Validation(format!(
            "Profile '{}' does not support OAuth connect",
            profile.name
        )));
    }

    Ok(profile)
}

async fn consume_pending_oauth_session(
    store: &PendingOAuthStore,
    session_id: &str,
    max_age: Duration,
    now: Instant,
) -> Result<PendingOAuthSession> {
    store
        .take_if_fresh(session_id, max_age, now)
        .await
        .ok_or_else(|| {
            AppError::Validation("OAuth session expired or was not found. Start again.".into())
        })
}

pub async fn connect_profile_oauth_start(
    State(state): State<AppState>,
    Path(profile_id): Path<String>,
) -> Result<Json<StartOAuthResponse>> {
    let config = AppConfig::load_from_path(&state.config_path)?;
    let profile = get_oauth_profile(&config, &profile_id)?;
    let login = match profile.provider_kind {
        Provider::OpenAI => rushdino_auth::oauth_pkce::start_login(),
        Provider::Anthropic => rushdino_auth::oauth_pkce::anthropic::start_anthropic_login(),
        _ => unreachable!(),
    };
    let session_id = uuid::Uuid::new_v4().to_string();
    let auth_url = login.auth_url.clone();
    state
        .pending_oauth
        .insert(
            session_id.clone(),
            PendingOAuthSession::from_login(profile.id.clone(), login, Instant::now()),
        )
        .await;

    Ok(Json(StartOAuthResponse {
        session_id,
        auth_url,
    }))
}

pub async fn connect_profile_oauth_complete(
    State(state): State<AppState>,
    Path(profile_id): Path<String>,
    Json(payload): Json<CompleteOAuthRequest>,
) -> Result<Json<serde_json::Value>> {
    let config = AppConfig::load_from_path(&state.config_path)?;
    let profile = get_oauth_profile(&config, &profile_id)?;
    let pending = consume_pending_oauth_session(
        &state.pending_oauth,
        &payload.session_id,
        OAUTH_PENDING_TTL,
        Instant::now(),
    )
    .await?;

    if pending.profile_id != profile.id {
        return Err(AppError::Validation(
            "OAuth session does not match the selected profile. Start again.".into(),
        ));
    }

    let client = reqwest::Client::new();
    let tokens = match profile.provider_kind {
        Provider::OpenAI => {
            let code = rushdino_auth::oauth_pkce::extract_authorization_code(
                &payload.redirect_url,
                &pending.state,
            )?;
            rushdino_auth::oauth_pkce::complete_login(&client, &code, &pending.verifier).await?
        }
        Provider::Anthropic => {
            let code = rushdino_auth::oauth_pkce::anthropic::extract_anthropic_code(
                &payload.redirect_url,
                &pending.verifier,
            )?;
            rushdino_auth::oauth_pkce::anthropic::complete_anthropic_login(
                &client,
                &code,
                &pending.verifier,
            )
            .await?
        }
        _ => unreachable!(),
    };
    let mut credentials = CredentialsConfig::load_from_path(&state.credentials_path)?;
    let mut secrets = credentials
        .profiles
        .entry(profile.id.clone())
        .or_default()
        .clone();
    secrets.access_token = Some(tokens.access_token);
    secrets.refresh_token = Some(tokens.refresh_token);
    secrets.token_expires_at = Some(tokens.expires_at);
    credentials.profiles.insert(profile.id.clone(), secrets);
    credentials.save_to_path(&state.credentials_path)?;

    let _ = crate::refresh_engine_provider(&state).await;

    Ok(Json(serde_json::json!({ "status": "connected" })))
}

pub async fn delete_profile(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let mut config = AppConfig::load_from_path(&state.config_path)?;
    let mut credentials = CredentialsConfig::load_from_path(&state.credentials_path)?;

    if config.default_profile_id.as_deref() == Some(id.as_str()) {
        config.default_profile_id = None;
    }
    config.fallback_profile_ids.retain(|fid| fid != &id);
    config.profiles.retain(|p| p.id != id);
    credentials.profiles.remove(&id);

    // If default profile was deleted, pick the first available one as default
    if config.default_profile_id.is_none() {
        config.default_profile_id = config.profiles.first().map(|p| p.id.clone());
    }

    config.save_to_path(&state.config_path)?;
    credentials.save_to_path(&state.credentials_path)?;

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
        return Ok(catalog_response(result.models, result.source));
    }
    Ok(catalog_response(models, "static_catalog"))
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

    Ok(Json(VerifyProviderResponse {
        // `ok` remains false for compatibility with callers that used it as a
        // readiness signal. Loading a local catalog does not verify a provider.
        ok: false,
        source: source.to_owned(),
        verification: "not_performed".to_owned(),
        remote_verified: false,
        message: if profile.provider_kind == Provider::OpenRouter {
            "OpenRouter model catalog is available. Catalog sync does not verify API-key validity or inference readiness."
        } else {
            "The local model catalog is available. No provider request or credential validation was performed; catalog entries do not establish remote availability, account entitlement, or inference readiness."
        }.to_owned(),
        model_count: models.len(),
    }))
}

pub(crate) fn load_profile_catalog(
    config: &AppConfig,
    profile_id: &str,
) -> Result<(ProviderProfile, Vec<ModelInfo>)> {
    if profile_id.eq_ignore_ascii_case("openai") {
        let profile = ProviderProfile {
            id: "openai".to_owned(),
            name: "OpenAI".to_owned(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::ApiKey,
            default_model: config.openai.model.clone(),
            base_url: None,
        };
        let defaults = rushdino_providers::catalog::get_static_models_for_auth(
            profile.provider_kind.clone(),
            &profile.auth_method,
        );
        return Ok((profile, defaults));
    }
    if profile_id.eq_ignore_ascii_case("anthropic") {
        let profile = ProviderProfile {
            id: "anthropic".to_owned(),
            name: "Anthropic".to_owned(),
            provider_kind: Provider::Anthropic,
            auth_method: AuthMethod::ApiKey,
            default_model: config.anthropic.model.clone(),
            base_url: None,
        };
        let defaults = rushdino_providers::catalog::get_static_models_for_auth(
            profile.provider_kind.clone(),
            &profile.auth_method,
        );
        return Ok((profile, defaults));
    }
    if profile_id.eq_ignore_ascii_case("ollama") {
        let profile = ProviderProfile {
            id: "ollama".to_owned(),
            name: "Ollama".to_owned(),
            provider_kind: Provider::Ollama,
            auth_method: AuthMethod::None,
            default_model: config.ollama.model.clone(),
            base_url: Some(config.ollama.base_url.clone()),
        };
        let defaults = rushdino_providers::catalog::get_static_models_for_auth(
            profile.provider_kind.clone(),
            &profile.auth_method,
        );
        return Ok((profile, defaults));
    }

    let profile = config
        .profiles
        .iter()
        .find(|p| p.id == profile_id)
        .cloned()
        .ok_or_else(|| AppError::Validation(format!("Profile not found: {}", profile_id)))?;

    let defaults = if profile.provider_kind == Provider::OpenRouter {
        crate::openrouter_catalog::cached_models(&config.data_dir, &profile)
    } else {
        rushdino_providers::catalog::get_static_models_for_auth(
            profile.provider_kind.clone(),
            &profile.auth_method,
        )
    };

    Ok((profile, defaults))
}

fn catalog_response(models: Vec<ModelInfo>, source: &'static str) -> Response {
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
mod tests {
    use std::time::{Duration, Instant};

    use rushdino_common::{
        config::{AuthMethod, Provider, ProviderProfile},
        AppError,
    };

    use crate::state::PendingOAuthStore;

    use super::{
        consume_pending_oauth_session, profile_supports_oauth_connect,
        validate_create_profile_request, CreateProfileRequest,
    };

    fn profile(provider_kind: Provider, auth_method: AuthMethod) -> ProviderProfile {
        ProviderProfile {
            id: "profile-1".to_owned(),
            name: "Test".to_owned(),
            provider_kind,
            auth_method,
            default_model: "gpt-5.3-codex".to_owned(),
            base_url: None,
        }
    }

    #[test]
    fn oauth_connect_is_offered_only_for_oauth_profiles() {
        for (provider, auth, supported) in [
            (Provider::OpenAI, AuthMethod::OAuth, true),
            (Provider::Anthropic, AuthMethod::OAuth, true),
            (Provider::OpenAI, AuthMethod::ApiKey, false),
        ] {
            let label = format!("{provider:?} {auth:?}");
            assert_eq!(
                profile_supports_oauth_connect(&profile(provider, auth)),
                supported,
                "{label}"
            );
        }
    }

    #[test]
    fn create_profile_requires_api_key_for_api_key_auth() {
        let err = validate_create_profile_request(&CreateProfileRequest {
            name: "OpenAI".to_owned(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::ApiKey,
            default_model: "gpt-5.4".to_owned(),
            base_url: None,
            api_key: None,
        })
        .expect_err("missing API key should be rejected");

        assert!(matches!(err, AppError::Validation(_)));
    }

    #[test]
    fn create_profile_allows_oauth_without_api_key() {
        validate_create_profile_request(&CreateProfileRequest {
            name: "OpenAI OAuth".to_owned(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::OAuth,
            default_model: "gpt-5.4".to_owned(),
            base_url: None,
            api_key: None,
        })
        .expect("OAuth profiles should not require an API key");
    }

    #[test]
    fn create_profile_rejects_oauth_for_ollama() {
        let err = validate_create_profile_request(&CreateProfileRequest {
            name: "Ollama".to_owned(),
            provider_kind: Provider::Ollama,
            auth_method: AuthMethod::OAuth,
            default_model: "llama3.2".to_owned(),
            base_url: Some("http://localhost:11434".to_owned()),
            api_key: None,
        })
        .expect_err("Ollama should not accept OAuth");

        assert!(matches!(err, AppError::Validation(_)));
    }

    #[tokio::test]
    async fn oauth_complete_rejects_unknown_pending_session() {
        let store = PendingOAuthStore::new();
        let error = consume_pending_oauth_session(
            &store,
            "missing",
            Duration::from_secs(300),
            Instant::now(),
        )
        .await
        .expect_err("missing session should fail");

        assert!(error.to_string().contains("expired"));
    }
}
