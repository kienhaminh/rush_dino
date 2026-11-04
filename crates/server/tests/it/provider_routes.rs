use crate::support;

use std::{collections::HashMap, time::Duration};

use axum::{
    body::{to_bytes, Body},
    extract::State,
    http::{HeaderMap, Method, Request, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::Value;
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use tower::util::ServiceExt;

#[derive(Clone, Copy)]
enum FakeProviderReply {
    Success,
    RemoteFailure,
    Malformed,
    Delay,
    ToolCall,
    Oversized,
    ThinkingOnly,
    Truncated,
    VercelVerificationRequired,
    OpenCodeFreeTier,
}

const ANTHROPIC_OK_STREAM: &str = "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":3}}}\n\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"OK\"}}\n\ndata: {\"type\":\"message_stop\"}\n\n";

#[derive(Clone)]
struct FakeProvider {
    requests: Arc<Mutex<Vec<(HeaderMap, Value)>>>,
    reply: Arc<Mutex<FakeProviderReply>>,
}

async fn fake_chat_completion(
    State(fake): State<FakeProvider>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    fake.requests.lock().unwrap().push((headers, body));
    let reply = *fake.reply.lock().unwrap();
    match reply {
        FakeProviderReply::Success => (
            StatusCode::OK,
            [("content-type", "text/event-stream")],
            Body::from(
                "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"OK\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
            ),
        )
            .into_response(),
        FakeProviderReply::ToolCall => (
            StatusCode::OK,
            [("content-type", "text/event-stream")],
            Body::from(
                "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call-1\",\"type\":\"function\",\"function\":{\"name\":\"bash\",\"arguments\":\"{}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\ndata: [DONE]\n\n",
            ),
        )
            .into_response(),
        FakeProviderReply::Oversized => (
            StatusCode::OK,
            [("content-type", "text/event-stream")],
            Body::from(format!(
                "data: {{\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"{}\"}},\"finish_reason\":\"stop\"}}]}}\n\ndata: [DONE]\n\n",
                "x".repeat(2048)
            )),
        )
            .into_response(),
        FakeProviderReply::ThinkingOnly | FakeProviderReply::Truncated => {
            (StatusCode::NOT_IMPLEMENTED, "Anthropic fixture only").into_response()
        }
        FakeProviderReply::VercelVerificationRequired => (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"error":{
                "type":"customer_verification_required",
                "message":"private-upstream-error-marker AI Gateway requires a valid credit card on file"
            }})),
        )
            .into_response(),
        FakeProviderReply::OpenCodeFreeTier => (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"type":"error","error":{
                "type":"FreeTierError",
                "message":"private-upstream-error-marker free models are only available in OpenCode"
            }})),
        )
            .into_response(),
        FakeProviderReply::RemoteFailure => (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error":{"message":"private-upstream-error-marker"}})),
        )
            .into_response(),
        FakeProviderReply::Malformed => {
            (StatusCode::OK, Body::from("not an event stream")).into_response()
        }
        FakeProviderReply::Delay => {
            tokio::time::sleep(Duration::from_secs(30)).await;
            (
                StatusCode::OK,
                [("content-type", "text/event-stream")],
                Body::from(
                    "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"OK\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
                ),
            )
                .into_response()
        }
    }
}

async fn fake_anthropic_message(
    State(fake): State<FakeProvider>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    fake.requests.lock().unwrap().push((headers, body));
    let reply = *fake.reply.lock().unwrap();
    match reply {
        FakeProviderReply::Success => (
            StatusCode::OK,
            [("content-type", "text/event-stream")],
            Body::from(ANTHROPIC_OK_STREAM),
        )
            .into_response(),
        FakeProviderReply::ThinkingOnly => (
            StatusCode::OK,
            [("content-type", "text/event-stream")],
            Body::from(
                "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"The user wants OK.\"}}\n\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"max_tokens\"},\"usage\":{\"output_tokens\":1024}}\n\ndata: {\"type\":\"message_stop\"}\n\n",
            ),
        )
            .into_response(),
        FakeProviderReply::Truncated => (
            StatusCode::OK,
            [("content-type", "text/event-stream")],
            Body::from(
                "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"OK\"}}\n\n",
            ),
        )
            .into_response(),
        FakeProviderReply::ToolCall
        | FakeProviderReply::Oversized
        | FakeProviderReply::VercelVerificationRequired
        | FakeProviderReply::OpenCodeFreeTier => {
            (StatusCode::NOT_IMPLEMENTED, "Chat Completions fixture only").into_response()
        }
        FakeProviderReply::RemoteFailure => (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error":{"message":"private-upstream-error-marker"}})),
        )
            .into_response(),
        FakeProviderReply::Malformed => (StatusCode::OK, Body::from("not json")).into_response(),
        FakeProviderReply::Delay => {
            tokio::time::sleep(Duration::from_secs(30)).await;
            (
                StatusCode::OK,
                [("content-type", "text/event-stream")],
                Body::from(ANTHROPIC_OK_STREAM),
            )
                .into_response()
        }
    }
}

fn profile(
    id: &str,
    provider_kind: Provider,
    auth_method: AuthMethod,
    base_url: Option<String>,
) -> ProviderProfile {
    ProviderProfile {
        id: id.to_owned(),
        name: id.to_owned(),
        provider_kind,
        auth_method,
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

async fn post_empty_json(app: &Router, uri: &str) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(uri)
                .header("origin", "http://localhost:3000")
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("send request");
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("read response body");
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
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
            Some("http://127.0.0.1:11434".to_owned()),
        ),
        profile(
            "openai-key-missing",
            Provider::OpenAI,
            AuthMethod::ApiKey,
            Some(fake_provider_url.clone()),
        ),
        profile(
            "openai-key-configured",
            Provider::OpenAI,
            AuthMethod::ApiKey,
            Some(fake_provider_url.clone()),
        ),
        profile(
            "openai-oauth-valid",
            Provider::OpenAI,
            AuthMethod::OAuth,
            None,
        ),
        profile(
            "openai-oauth-expired",
            Provider::OpenAI,
            AuthMethod::OAuth,
            None,
        ),
        profile(
            "anthropic-oauth-expired",
            Provider::Anthropic,
            AuthMethod::OAuth,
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
        let listed_models = models.as_array().unwrap();
        if profile.provider_kind == Provider::OpenAI {
            assert!(listed_models.iter().all(|model| model["id"] != "gpt-5.5"));
            assert!(listed_models
                .iter()
                .any(|model| model["id"] == "gpt-5.6-sol"));
        }

        let (status, _, verification) =
            get_json(&app, &format!("/api/providers/{}/verify", profile.id)).await;
        assert_eq!(status, StatusCode::OK, "profile {}", profile.id);
        assert_eq!(verification["ok"], false);
        assert_eq!(verification["source"], "static_catalog");
        assert_eq!(verification["verification"], "not_performed");
        assert_eq!(verification["remoteVerified"], false);
        assert_eq!(verification["modelCount"], listed_models.len());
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

#[tokio::test]
async fn test_connection_makes_bounded_authenticated_inference_and_sanitizes_failures() {
    let home = tempfile::tempdir().expect("create fixture home");
    let fake = FakeProvider {
        requests: Arc::default(),
        reply: Arc::new(Mutex::new(FakeProviderReply::Success)),
    };
    let fake_listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind fake provider transport");
    let fake_url = format!("http://{}/v1", fake_listener.local_addr().unwrap());
    let fake_app = Router::new()
        .route("/v1/chat/completions", post(fake_chat_completion))
        .route("/v1/messages", post(fake_anthropic_message))
        .with_state(fake.clone());
    let fake_task = tokio::spawn(async move {
        axum::serve(fake_listener, fake_app)
            .await
            .expect("fake provider server");
    });

    let configured_profile = profile(
        "selected-profile",
        Provider::OpenAI,
        AuthMethod::ApiKey,
        Some(fake_url),
    );
    let mut profile_secrets = HashMap::new();
    profile_secrets.insert(
        configured_profile.id.clone(),
        ProfileSecrets {
            api_key: Some("fixture-api-key-1".to_owned()),
            ..ProfileSecrets::default()
        },
    );
    let credentials = CredentialsConfig {
        profiles: profile_secrets,
        ..CredentialsConfig::default()
    };
    let config = AppConfig {
        profiles: vec![configured_profile],
        chat_model_choice: Some(support::chat_on("selected-profile", "fixture-model-1")),
        ..AppConfig::default()
    };
    let (app, state) = support::build_test_app_with_state(home.path(), config, credentials).await;
    let pool = state.pool();
    let conversations_before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM conversations")
        .fetch_one(pool.as_ref())
        .await
        .expect("count conversations before connection tests");
    let runs_before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM runtime_runs")
        .fetch_one(pool.as_ref())
        .await
        .expect("count runs before connection tests");

    let (status, success) =
        post_empty_json(&app, "/api/providers/selected-profile/test-connection").await;
    assert_eq!(status, StatusCode::OK, "{success}");
    assert_eq!(success["ok"], true);
    assert_eq!(success["verification"], "verified");
    assert_eq!(success["remoteVerified"], true);
    assert_eq!(success["model"], "fixture-model-1");
    let (headers, request) = fake.requests.lock().unwrap()[0].clone();
    assert_eq!(headers["authorization"], "Bearer fixture-api-key-1");
    assert_eq!(request["model"], "fixture-model-1");
    assert_eq!(request["messages"].as_array().unwrap().len(), 2);
    assert_eq!(request["messages"][0]["role"], "developer");
    assert_eq!(
        request["messages"][0]["content"],
        "This is a connection test. Reply briefly."
    );
    assert_eq!(request["messages"][1]["role"], "user");
    assert_eq!(request["messages"][1]["content"], "Reply with OK.");
    assert!(request["tools"].is_null());
    let max_tokens = request["max_tokens"]
        .as_u64()
        .or_else(|| request["max_completion_tokens"].as_u64())
        .expect("bounded completion token count");
    assert_eq!(max_tokens, 1024, "reasoning models need room to answer");

    let config_path = home.path().join("config.toml");
    let credentials_path = home.path().join("credentials.toml");
    let mut edited_config = AppConfig::load_from_path(&config_path).expect("load saved config");
    edited_config.chat_model_choice =
        Some(support::chat_on("selected-profile", "fixture-model-edited"));
    edited_config
        .save_to_path(&config_path)
        .expect("save edited profile");
    let mut edited_credentials =
        CredentialsConfig::load_from_path(&credentials_path).expect("load saved credentials");
    edited_credentials
        .profiles
        .get_mut("selected-profile")
        .unwrap()
        .api_key = Some("fixture-api-key-edited".to_owned());
    edited_credentials
        .save_to_path(&credentials_path)
        .expect("save edited credentials");

    let (status, edited) =
        post_empty_json(&app, "/api/providers/selected-profile/test-connection").await;
    assert_eq!(status, StatusCode::OK, "{edited}");
    assert_eq!(edited["model"], "fixture-model-edited");
    let (headers, request) = fake.requests.lock().unwrap()[1].clone();
    assert_eq!(headers["authorization"], "Bearer fixture-api-key-edited");
    assert_eq!(request["model"], "fixture-model-edited");

    *fake.reply.lock().unwrap() = FakeProviderReply::RemoteFailure;
    let (status, remote_failure) =
        post_empty_json(&app, "/api/providers/selected-profile/test-connection").await;
    assert_eq!(status, StatusCode::OK, "{remote_failure}");
    assert_eq!(remote_failure["ok"], false);
    assert_eq!(remote_failure["verification"], "failed");
    assert_eq!(remote_failure["remoteVerified"], false);
    assert_eq!(
        remote_failure["message"],
        "Connection test failed. Check the profile credentials."
    );
    assert!(!remote_failure
        .to_string()
        .contains("private-upstream-error-marker"));
    assert!(!remote_failure
        .to_string()
        .contains("fixture-api-key-edited"));

    for (reply, expected) in [
        (
            FakeProviderReply::VercelVerificationRequired,
            "Vercel AI Gateway needs a credit card on file before it serves requests. Add one in your Vercel dashboard, then test again.",
        ),
        (
            FakeProviderReply::OpenCodeFreeTier,
            "OpenCode free models only work inside OpenCode itself. Pick a paid OpenCode Zen model, then test again.",
        ),
    ] {
        *fake.reply.lock().unwrap() = reply;
        let (status, refused) =
            post_empty_json(&app, "/api/providers/selected-profile/test-connection").await;
        assert_eq!(status, StatusCode::OK, "{refused}");
        assert_eq!(refused["ok"], false);
        assert_eq!(refused["verification"], "failed");
        assert_eq!(refused["message"], expected);
        assert!(!refused.to_string().contains("private-upstream-error-marker"));
        assert!(!refused.to_string().contains("fixture-api-key-edited"));
    }

    *fake.reply.lock().unwrap() = FakeProviderReply::Malformed;
    let (status, malformed) =
        post_empty_json(&app, "/api/providers/selected-profile/test-connection").await;
    assert_eq!(status, StatusCode::OK, "{malformed}");
    assert_eq!(malformed["ok"], false);
    assert_eq!(malformed["verification"], "failed");
    assert_eq!(malformed["remoteVerified"], false);

    for reply in [FakeProviderReply::ToolCall, FakeProviderReply::Oversized] {
        *fake.reply.lock().unwrap() = reply;
        let (status, unexpected) =
            post_empty_json(&app, "/api/providers/selected-profile/test-connection").await;
        assert_eq!(status, StatusCode::OK, "{unexpected}");
        assert_eq!(unexpected["ok"], false);
        assert_eq!(unexpected["verification"], "failed");
        assert_eq!(
            unexpected["message"],
            "The provider answered, but not with a short text reply. Check the chosen model."
        );
    }

    CredentialsConfig::default()
        .save_to_path(&credentials_path)
        .expect("remove profile credentials");
    let requests_before_missing_auth = fake.requests.lock().unwrap().len();
    let (status, missing_auth) =
        post_empty_json(&app, "/api/providers/selected-profile/test-connection").await;
    assert_eq!(status, StatusCode::OK, "{missing_auth}");
    assert_eq!(missing_auth["ok"], false);
    assert_eq!(missing_auth["verification"], "failed");
    assert_eq!(
        fake.requests.lock().unwrap().len(),
        requests_before_missing_auth
    );

    let (status, missing_profile) =
        post_empty_json(&app, "/api/providers/missing/test-connection").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{missing_profile}");
    let conversations_after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM conversations")
        .fetch_one(pool.as_ref())
        .await
        .expect("count conversations after connection tests");
    let runs_after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM runtime_runs")
        .fetch_one(pool.as_ref())
        .await
        .expect("count runs after connection tests");
    assert_eq!(conversations_after, conversations_before);
    assert_eq!(runs_after, runs_before);
    fake_task.abort();
}

#[tokio::test]
async fn test_connection_uses_saved_anthropic_oauth_credentials() {
    let home = tempfile::tempdir().expect("create fixture home");
    let fake = FakeProvider {
        requests: Arc::default(),
        reply: Arc::new(Mutex::new(FakeProviderReply::Success)),
    };
    let fake_listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind fake provider transport");
    let fake_url = format!("http://{}", fake_listener.local_addr().unwrap());
    let fake_app = Router::new()
        .route("/v1/chat/completions", post(fake_chat_completion))
        .route("/v1/messages", post(fake_anthropic_message))
        .with_state(fake.clone());
    let fake_task = tokio::spawn(async move {
        axum::serve(fake_listener, fake_app)
            .await
            .expect("fake provider server");
    });

    let configured_profile = profile(
        "anthropic-oauth",
        Provider::Anthropic,
        AuthMethod::OAuth,
        Some(fake_url),
    );
    let mut profile_secrets = HashMap::new();
    profile_secrets.insert(
        configured_profile.id.clone(),
        ProfileSecrets {
            access_token: Some("fixture-anthropic-access-token".to_owned()),
            ..ProfileSecrets::default()
        },
    );
    let config = AppConfig {
        profiles: vec![configured_profile],
        chat_model_choice: Some(support::chat_on("anthropic-oauth", "claude-fixture-model")),
        ..AppConfig::default()
    };
    let app = support::build_test_app(
        home.path(),
        config,
        CredentialsConfig {
            profiles: profile_secrets,
            ..CredentialsConfig::default()
        },
    )
    .await;

    let (status, result) =
        post_empty_json(&app, "/api/providers/anthropic-oauth/test-connection").await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["ok"], true);
    assert_eq!(result["remoteVerified"], true);
    assert_eq!(result["model"], "claude-fixture-model");
    let (headers, request) = fake.requests.lock().unwrap()[0].clone();
    assert_eq!(
        headers["authorization"],
        "Bearer fixture-anthropic-access-token"
    );
    assert_eq!(headers["x-app"], "cli");
    assert_eq!(request["model"], "claude-fixture-model");
    assert_eq!(request["messages"].as_array().unwrap().len(), 1);
    assert_eq!(request["messages"][0]["role"], "user");
    assert_eq!(request["messages"][0]["content"], "Reply with OK.");
    assert!(request["system"]
        .to_string()
        .contains("This is a connection test. Reply briefly."));
    assert!(request["tools"].is_null());
    assert_eq!(request["max_tokens"].as_u64(), Some(1024));

    *fake.reply.lock().unwrap() = FakeProviderReply::ThinkingOnly;
    let (status, thinking) =
        post_empty_json(&app, "/api/providers/anthropic-oauth/test-connection").await;
    assert_eq!(status, StatusCode::OK, "{thinking}");
    assert_eq!(
        thinking["ok"], true,
        "a reasoning-only reply proves inference"
    );

    *fake.reply.lock().unwrap() = FakeProviderReply::Truncated;
    let (status, truncated) =
        post_empty_json(&app, "/api/providers/anthropic-oauth/test-connection").await;
    assert_eq!(status, StatusCode::OK, "{truncated}");
    assert_eq!(
        truncated["ok"], false,
        "a stream without message_stop is incomplete"
    );
    assert_eq!(
        truncated["message"],
        "The provider response was incomplete. Try again."
    );
    fake_task.abort();
}

#[tokio::test]
async fn test_connection_resolves_unsaved_built_in_profile() {
    let home = tempfile::tempdir().expect("create fixture home");
    let fake = FakeProvider {
        requests: Arc::default(),
        reply: Arc::new(Mutex::new(FakeProviderReply::Success)),
    };
    let fake_listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind fake provider transport");
    let fake_url = format!("http://{}/v1", fake_listener.local_addr().unwrap());
    let fake_app = Router::new()
        .route("/v1/chat/completions", post(fake_chat_completion))
        .with_state(fake.clone());
    let fake_task = tokio::spawn(async move {
        axum::serve(fake_listener, fake_app)
            .await
            .expect("fake provider server");
    });
    let mut config = AppConfig::default();
    config.ollama.base_url = fake_url;
    config.ollama.model = "fixture-local-model".to_owned();
    let app = support::build_test_app(home.path(), config, CredentialsConfig::default()).await;

    let (status, result) = post_empty_json(&app, "/api/providers/ollama/test-connection").await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["ok"], true);
    assert_eq!(result["model"], "fixture-local-model");
    let (_, request) = fake.requests.lock().unwrap()[0].clone();
    assert_eq!(request["model"], "fixture-local-model");
    fake_task.abort();
}

#[tokio::test]
async fn test_connection_times_out_slow_provider_request() {
    let home = tempfile::tempdir().expect("create fixture home");
    let fake = FakeProvider {
        requests: Arc::default(),
        reply: Arc::new(Mutex::new(FakeProviderReply::Delay)),
    };
    let fake_listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind fake provider transport");
    let fake_url = format!("http://{}/v1", fake_listener.local_addr().unwrap());
    let fake_app = Router::new()
        .route("/v1/chat/completions", post(fake_chat_completion))
        .with_state(fake.clone());
    let fake_task = tokio::spawn(async move {
        axum::serve(fake_listener, fake_app)
            .await
            .expect("fake provider server");
    });
    let mut profile_secrets = HashMap::new();
    profile_secrets.insert(
        "slow-profile".to_owned(),
        ProfileSecrets {
            api_key: Some("fixture-api-key".to_owned()),
            ..ProfileSecrets::default()
        },
    );
    let app = support::build_test_app(
        home.path(),
        AppConfig {
            profiles: vec![profile(
                "slow-profile",
                Provider::OpenAI,
                AuthMethod::ApiKey,
                Some(fake_url),
            )],
            chat_model_choice: Some(support::chat_on("slow-profile", "fixture-model")),
            ..AppConfig::default()
        },
        CredentialsConfig {
            profiles: profile_secrets,
            ..CredentialsConfig::default()
        },
    )
    .await;

    let (status, result) = tokio::time::timeout(
        Duration::from_secs(25),
        post_empty_json(&app, "/api/providers/slow-profile/test-connection"),
    )
    .await
    .expect("bounded provider test request");
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["ok"], false);
    assert_eq!(result["verification"], "failed");
    assert_eq!(result["remoteVerified"], false);
    assert!(result["message"].as_str().unwrap().contains("timed out"));
    assert_eq!(fake.requests.lock().unwrap().len(), 1);
    fake_task.abort();
}
