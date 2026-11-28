use std::time::{Duration, Instant};

use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppError,
};

use crate::{
    provider_profiles::{consume_pending_oauth_session, profile_supports_oauth_connect},
    state::PendingOAuthStore,
};

use super::{validate_create_profile_request, CreateProfileRequest};

fn profile(provider_kind: Provider, auth_method: AuthMethod) -> ProviderProfile {
    ProviderProfile {
        id: "profile-1".to_owned(),
        name: "Test".to_owned(),
        provider_kind,
        auth_method,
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
fn create_profile_requires_an_api_key_only_for_api_key_auth() {
    for (case, provider_kind, auth_method, base_url, valid) in [
        (
            "API-key auth without a key",
            Provider::OpenAI,
            AuthMethod::ApiKey,
            None,
            false,
        ),
        (
            "OAuth without a key",
            Provider::OpenAI,
            AuthMethod::OAuth,
            None,
            true,
        ),
        (
            "OAuth for a key-only provider",
            Provider::OpenRouter,
            AuthMethod::OAuth,
            None,
            false,
        ),
    ] {
        let result = validate_create_profile_request(&CreateProfileRequest {
            name: case.to_owned(),
            provider_kind,
            auth_method,
            base_url,
            api_key: None,
        });
        match result {
            Ok(()) => assert!(valid, "{case}: accepted"),
            Err(err) => {
                assert!(!valid, "{case}: rejected with {err}");
                assert!(matches!(err, AppError::Validation(_)), "{case}: {err}");
            }
        }
    }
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
