use crate::support;

use std::{collections::HashMap, time::Duration};

use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
    Router,
};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::Value;
use tokio::net::TcpListener;
use tower::util::ServiceExt;

fn profile(
    id: &str,
    provider_kind: Provider,
    auth_method: AuthMethod,
    default_model: &str,
    base_url: Option<String>,
) -> ProviderProfile {
    ProviderProfile {
        id: id.to_owned(),
        name: id.to_owned(),
        provider_kind,
        auth_method,
        default_model: default_model.to_owned(),
        base_url,
    }
}

async fn get_json(app: &Router, uri: &str) -> (StatusCode, axum::http::HeaderMap, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri(uri)
                .header("origin", "http://localhost:3000")
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("send request");
    let status = response.status();
    let headers = response.headers().clone();
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("read response body");
    let body = serde_json::from_slice(&body).expect("response should be JSON");
    (status, headers, body)
}

#[tokio::test]
async fn provider_model_routes_report_catalog_metadata_without_provider_or_credential_probes() {
    let home = tempfile::tempdir().expect("create fixture home");
    let fake_provider = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind fake provider transport");
    let fake_provider_url = format!("http://{}/v1", fake_provider.local_addr().unwrap());

    let profiles = vec![
        profile(
            "offline-ollama",
            Provider::Ollama,
            AuthMethod::None,
            "llama3.2",
            Some("http://127.0.0.1:11434".to_owned()),
        ),
        profile(
            "openai-key-missing",
            Provider::OpenAI,
            AuthMethod::ApiKey,
            "gpt-4.1-mini",
            Some(fake_provider_url.clone()),
        ),
        profile(
            "openai-key-configured",
            Provider::OpenAI,
            AuthMethod::ApiKey,
            "gpt-4.1-mini",
            Some(fake_provider_url.clone()),
        ),
        profile(
            "openai-oauth-valid",
            Provider::OpenAI,
            AuthMethod::OAuth,
            "gpt-5.3-codex",
            None,
        ),
        profile(
            "openai-oauth-expired",
            Provider::OpenAI,
            AuthMethod::OAuth,
            "gpt-5.3-codex",
            None,
        ),
        profile(
            "anthropic-oauth-expired",
            Provider::Anthropic,
            AuthMethod::OAuth,
            "claude-sonnet-4-20250514",
            None,
        ),
    ];

    let mut profile_secrets = HashMap::new();
    profile_secrets.insert(
        "openai-key-configured".to_owned(),
        ProfileSecrets {
            api_key: Some("sk-fixture-secret".to_owned()),
            ..ProfileSecrets::default()
        },
    );
    profile_secrets.insert(
        "openai-oauth-valid".to_owned(),
        ProfileSecrets {
            access_token: Some("oauth-valid-fixture-secret".to_owned()),
            ..ProfileSecrets::default()
        },
    );
    profile_secrets.insert(
        "openai-oauth-expired".to_owned(),
        ProfileSecrets {
            access_token: Some("oauth-expired-fixture-secret".to_owned()),
            refresh_token: Some("refresh-failure-fixture-secret".to_owned()),
            token_expires_at: Some(0),
            ..ProfileSecrets::default()
        },
    );
    profile_secrets.insert(
        "anthropic-oauth-expired".to_owned(),
        ProfileSecrets {
            access_token: Some("anthropic-expired-fixture-secret".to_owned()),
            refresh_token: Some("anthropic-refresh-failure-fixture-secret".to_owned()),
            token_expires_at: Some(0),
            ..ProfileSecrets::default()
        },
    );
    let credentials = CredentialsConfig {
        profiles: profile_secrets,
        ..CredentialsConfig::default()
    };

    let config = AppConfig {
        background_model: Some(rushdino_common::config::BackgroundModel::new(
            "offline-ollama".to_owned(),
            "llama3.2".to_owned(),
        )),
        profiles: profiles.clone(),
        ..AppConfig::default()
    };
    let app = support::build_test_app(home.path(), config, credentials).await;
    let credentials_path = home.path().join("credentials.toml");
    let credentials_before = std::fs::read(&credentials_path).expect("read fixture credentials");

    let expected_secrets = [
        "sk-fixture-secret",
        "oauth-valid-fixture-secret",
        "oauth-expired-fixture-secret",
        "refresh-failure-fixture-secret",
        "anthropic-expired-fixture-secret",
        "anthropic-refresh-failure-fixture-secret",
    ];

    let (status, _, listed_profiles_json) = get_json(&app, "/api/profiles").await;
    assert_eq!(status, StatusCode::OK);
    let listed_profiles = listed_profiles_json.as_array().unwrap();
    assert_eq!(listed_profiles.len(), profiles.len());
    for profile in &profiles {
        assert!(listed_profiles
            .iter()
            .any(|listed| listed["id"].as_str() == Some(profile.id.as_str())));
    }
    let extra_profiles: Vec<_> = listed_profiles
        .iter()
        .filter(|listed| {
            !profiles
                .iter()
                .any(|profile| listed["id"].as_str() == Some(profile.id.as_str()))
        })
        .collect();
    assert!(
        extra_profiles.is_empty(),
        "configured providers must not produce duplicate synthetic profiles"
    );
    let serialized_profiles = listed_profiles_json.to_string();
    for secret in expected_secrets {
        assert!(
            !serialized_profiles.contains(secret),
            "profile configuration response leaked a fixture secret"
        );
    }

    for profile in &profiles {
        let expected_models = rushdino_providers::catalog::get_static_models_for_auth(
            profile.provider_kind.clone(),
            &profile.auth_method,
        );

        let (status, headers, models) =
            get_json(&app, &format!("/api/providers/{}/models", profile.id)).await;
        assert_eq!(status, StatusCode::OK, "profile {}", profile.id);
        assert_eq!(
            headers["access-control-allow-origin"],
            "http://localhost:3000"
        );
        let exposed: Vec<_> = headers["access-control-expose-headers"]
            .to_str()
            .unwrap()
            .split(',')
            .map(str::trim)
            .collect();
        assert!(exposed.contains(&"x-rushdino-model-source"));
        assert!(exposed.contains(&"x-rushdino-remote-verified"));
        assert_eq!(
            headers
                .get("x-rushdino-model-source")
                .and_then(|value| value.to_str().ok()),
            Some("static_catalog")
        );
        assert_eq!(
            headers
                .get("x-rushdino-remote-verified")
                .and_then(|value| value.to_str().ok()),
            Some("false")
        );
        assert_eq!(models.as_array().unwrap().len(), expected_models.len());

        let (status, _, verification) =
            get_json(&app, &format!("/api/providers/{}/verify", profile.id)).await;
        assert_eq!(status, StatusCode::OK, "profile {}", profile.id);
        assert_eq!(verification["ok"], false);
        assert_eq!(verification["source"], "static_catalog");
        assert_eq!(verification["verification"], "not_performed");
        assert_eq!(verification["remoteVerified"], false);
        assert_eq!(verification["modelCount"], expected_models.len());
        assert!(verification["message"]
            .as_str()
            .unwrap()
            .contains("No provider request or credential validation was performed"));

        let serialized = format!("{models}{verification}");
        for secret in expected_secrets {
            assert!(
                !serialized.contains(secret),
                "response leaked a fixture secret"
            );
        }
    }

    for route in ["models", "verify"] {
        let (status, _, error) = get_json(&app, &format!("/api/providers/unknown/{route}")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(error["error"]
            .as_str()
            .unwrap()
            .contains("Profile not found: unknown"));
    }

    assert_eq!(
        std::fs::read(&credentials_path).expect("read credentials after route calls"),
        credentials_before,
        "catalog routes must not refresh or rewrite credentials"
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(100), fake_provider.accept())
            .await
            .is_err(),
        "catalog routes must not contact the provider endpoint"
    );
}
