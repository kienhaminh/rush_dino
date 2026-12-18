//! An expired OAuth sign-in is refreshed once, through the provider's token endpoint, and the new
//! pair is stored; a refresh the provider refuses asks the user to sign in again.
//!
//! The server runs as a child process with both token endpoints pointed at a mock.
//!
//! Failure modes this guards:
//! - a refused refresh falls back to the expired access token, so the profile looks connected and
//!   every request fails at the provider;
//! - the sign-in-again error is swallowed into the generic "Connect a provider to start";
//! - a refused refresh wipes the stored refresh token;
//! - a successful refresh is used but not stored, so the next start spends the old refresh token;
//! - OpenAI and Anthropic follow different lifecycles.
//!
//! Writes `oauth_refresh.json` to `$CARGO_TARGET_TMPDIR`.
use std::sync::{Arc, Mutex};

use axum::{body::Bytes, extract::State, http::StatusCode, routing::post, Json, Router};
use reqwest::Method;
use rushdino_common::{
    config::{AuthMethod, ProfileSecrets, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use tokio::sync::Semaphore;

use crate::support::{
    server::{start_server_with_env, wait_until, write_artifact, ServerProcess},
    signed::OwnedServer,
};

const SECRET: &str = "oauth-refresh-operator-secret";

type Seen = Arc<Mutex<Vec<String>>>;

async fn token(
    State((seen, good_refresh)): State<(Seen, Arc<Semaphore>)>,
    body: Bytes,
) -> (StatusCode, Json<Value>) {
    let body = String::from_utf8_lossy(&body).into_owned();
    let refresh = serde_json::from_str::<Value>(&body)
        .ok()
        .and_then(|json| json["refresh_token"].as_str().map(str::to_owned))
        .or_else(|| {
            url::form_urlencoded::parse(body.as_bytes())
                .find(|(key, _)| key == "refresh_token")
                .map(|(_, value)| value.into_owned())
        })
        .unwrap_or_default();
    seen.lock().unwrap().push(refresh.clone());
    if refresh.starts_with("revoked") {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "invalid_grant"})),
        );
    }
    good_refresh
        .acquire()
        .await
        .expect("refresh released")
        .forget();
    (
        StatusCode::OK,
        Json(json!({
            "access_token": format!("fresh-{refresh}"),
            "refresh_token": format!("next-{refresh}"),
            "expires_in": 3600,
        })),
    )
}

async fn main_reply(Json(body): Json<Value>) -> String {
    let chunk = json!({"choices": [{"index": 0, "delta": {"content": format!("main:{}", body["model"])}, "finish_reason": "stop"}]});
    format!("data: {chunk}\n\ndata: [DONE]\n\n")
}

fn oauth_profile(id: &str, kind: Provider) -> ProviderProfile {
    ProviderProfile {
        id: id.into(),
        name: id.into(),
        provider_kind: kind,
        auth_method: AuthMethod::OAuth,
        base_url: None,
    }
}

fn expired(refresh: &str) -> ProfileSecrets {
    ProfileSecrets {
        access_token: Some(format!("stale-{refresh}")),
        refresh_token: Some(refresh.into()),
        token_expires_at: Some(1),
        ..Default::default()
    }
}

// A long-lived provider must adopt a rotated token, and disconnect must revoke
// its next request even if that connection also has an API key stored.
#[tokio::test]
async fn claude_provider_reloads_the_pinned_connection_before_each_call() {
    use rushdino_common::models::{Message, Role};
    use rushdino_providers::{
        types::{AnthropicAuth, ChatRequest, ProviderConfig, TokenProvider},
        ProviderService,
    };

    #[derive(Debug)]
    struct TestTokenProvider(rushdino_auth::CachedTokenSource);

    #[async_trait::async_trait]
    impl TokenProvider for TestTokenProvider {
        async fn valid_token(&self) -> rushdino_common::Result<String> {
            self.0.valid_token().await
        }
    }

    async fn reply(headers: axum::http::HeaderMap) -> String {
        assert!(!headers.contains_key("x-api-key"));
        let text = headers["authorization"].to_str().unwrap();
        let delta =
            json!({"type":"content_block_delta", "delta":{"type":"text_delta", "text":text}});
        format!("data: {delta}\n\ndata: {{\"type\":\"message_stop\"}}\n\n")
    }
    let mut mock = OwnedServer::start(Router::new().route("/v1/messages", post(reply))).await;
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("credentials.toml");
    let profile = oauth_profile("claude", Provider::Anthropic);
    let provider = ProviderService::from_config(&ProviderConfig::Anthropic {
        auth: AnthropicAuth::OAuthProfile {
            token_provider: std::sync::Arc::new(TestTokenProvider(
                rushdino_auth::CachedTokenSource::new(profile.clone(), path.clone()),
            )),
        },
        model: "claude-opus-5-5".into(),
        base_url: Some(mock.base.clone()),
    })
    .unwrap();
    let request = ChatRequest {
        messages: vec![Message::new("user", Role::User, "hello")],
        tools: None,
        temperature: None,
        max_tokens: Some(128),
        model: None,
        thinking_level: None,
        prompt_cache_key: None,
        system_layers: None,
        mcp_bridge: None,
        cli_sandbox: Default::default(),
        tools_off: false,
    };
    let mut credentials = CredentialsConfig::default();
    for token in ["original-test-token", "rotated-test-token"] {
        credentials.profiles.insert(
            profile.id.clone(),
            ProfileSecrets {
                access_token: Some(token.into()),
                token_expires_at: Some(rushdino_common::time::unix_secs() as i64 + 3600),
                api_key: Some("must-not-fallback".into()),
                ..Default::default()
            },
        );
        credentials.save_to_path(&path).unwrap();
        let response = provider.chat(request.clone()).await.unwrap();
        assert_eq!(response.content, format!("Bearer {token}"));
    }
    credentials
        .profiles
        .get_mut(&profile.id)
        .unwrap()
        .access_token = None;
    credentials.save_to_path(&path).unwrap();
    let error = provider.chat(request).await.unwrap_err();
    assert!(error.to_string().contains("not signed in"), "{error}");
    mock.stop().await;
}

async fn start(
    home: &std::path::Path,
    profiles: Vec<(ProviderProfile, ProfileSecrets)>,
    token_base: &str,
    main_base: &str,
) -> ServerProcess {
    rushdino_common::init::ensure_rushdino_dir_at(home).expect("home");
    let mut config = AppConfig::load_from_path(&home.join("config.toml")).expect("load config");
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .expect("free port")
        .local_addr()
        .expect("addr")
        .port();
    config.host = "127.0.0.1".into();
    config.port = port;
    config.profiles.push(ProviderProfile {
        id: "main-openai".into(),
        name: "Main OpenAI".into(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        base_url: Some(format!("{main_base}/v1")),
    });
    config.chat_model_choice = Some(crate::support::chat_on("main-openai", "gpt-6.1-terra"));
    let mut credentials = CredentialsConfig {
        api_secret: Some(SECRET.into()),
        ..Default::default()
    };
    credentials.profiles.insert(
        "main-openai".into(),
        ProfileSecrets {
            access_token: Some("main-openai-test-key".into()),
            ..Default::default()
        },
    );
    for (profile, secrets) in profiles {
        credentials.profiles.insert(profile.id.clone(), secrets);
        config.profiles.push(profile);
    }
    config
        .save_to_path(&home.join("config.toml"))
        .expect("save config");
    credentials
        .save_to_path(&home.join("credentials.toml"))
        .expect("save credentials");
    let openai = format!("{token_base}/openai/token");
    let anthropic = format!("{token_base}/anthropic/token");
    start_server_with_env(
        home,
        port,
        SECRET,
        &[
            ("RUSHDINO_OPENAI_OAUTH_TOKEN_URL", &openai),
            ("RUSHDINO_ANTHROPIC_OAUTH_TOKEN_URL", &anthropic),
        ],
    )
    .await
}

fn stored(home: &std::path::Path, profile: &str) -> ProfileSecrets {
    CredentialsConfig::load_from_path(&home.join("credentials.toml"))
        .unwrap()
        .profiles
        .remove(profile)
        .unwrap()
}

#[tokio::test]
async fn refused_refresh_asks_to_sign_in_again_and_a_good_one_is_stored() {
    let seen = Seen::default();
    let good_refresh = Arc::new(Semaphore::new(0));
    let tokens = OwnedServer::start(
        Router::new()
            .route("/openai/token", post(token))
            .route("/anthropic/token", post(token))
            .with_state((seen.clone(), good_refresh.clone())),
    )
    .await;
    let main = OwnedServer::start(
        Router::new().merge(crate::support::responses_mock::routes(post(main_reply))),
    )
    .await;

    let revoked_home = tempfile::tempdir().unwrap();
    let revoked = start(
        revoked_home.path(),
        vec![
            (
                oauth_profile("openai-oauth", Provider::OpenAI),
                expired("revoked-openai"),
            ),
            (
                oauth_profile("anthropic-oauth", Provider::Anthropic),
                expired("revoked-anthropic"),
            ),
        ],
        &tokens.base,
        &main.base,
    )
    .await;
    let health = revoked.api.get("/healthz").await;
    assert_eq!(health["chat_ready"], true, "{health}");
    assert_eq!(health["provider"], "openai", "{health}");
    let mut refusals = Vec::new();
    for (profile, model) in [
        ("openai-oauth", "gpt-6.2-sol"),
        ("anthropic-oauth", "claude-opus-5-5"),
    ] {
        let (status, body) = revoked
            .api
            .call(
                Method::POST,
                "/api/chat",
                Some(json!({"message": "probe", "profile_id": profile, "model": model})),
            )
            .await;
        assert_eq!(
            status,
            reqwest::StatusCode::BAD_GATEWAY,
            "{profile}: {body}"
        );
        let error = body["error"].as_str().unwrap_or("");
        assert!(error.contains("Sign in again"), "{profile}: {body}");
        assert!(!error.contains("stale-"), "{profile}: {body}");
        refusals.push(json!({"profile": profile, "status": status.as_u16(), "body": body}));
    }
    assert_eq!(
        stored(revoked_home.path(), "openai-oauth")
            .refresh_token
            .as_deref(),
        Some("revoked-openai")
    );
    assert_eq!(
        stored(revoked_home.path(), "anthropic-oauth")
            .refresh_token
            .as_deref(),
        Some("revoked-anthropic")
    );
    revoked.kill().await;

    let good_home = tempfile::tempdir().unwrap();
    let good = start(
        good_home.path(),
        vec![(
            oauth_profile("anthropic-oauth", Provider::Anthropic),
            ProfileSecrets {
                token_expires_at: Some(rushdino_common::time::unix_secs() as i64 + 240),
                ..expired("good-anthropic")
            },
        )],
        &tokens.base,
        &main.base,
    )
    .await;
    let good_health = good.api.get("/healthz").await;
    assert_eq!(good_health["chat_ready"], true, "{good_health}");
    wait_until("good refresh request", || async {
        seen.lock()
            .unwrap()
            .iter()
            .any(|r| r == "good-anthropic")
            .then_some(())
    })
    .await;
    // Main readiness does not await the quota worker's OAuth refresh.
    assert_eq!(
        stored(good_home.path(), "anthropic-oauth")
            .access_token
            .as_deref(),
        Some("stale-good-anthropic")
    );
    good_refresh.add_permits(1);
    let refreshed = wait_until("refreshed credentials stored", || async {
        let secrets = stored(good_home.path(), "anthropic-oauth");
        secrets
            .access_token
            .as_deref()
            .is_some_and(|token| token == "fresh-good-anthropic")
            .then_some(secrets)
    })
    .await;
    assert_eq!(
        refreshed.access_token.as_deref(),
        Some("fresh-good-anthropic")
    );
    assert_eq!(
        refreshed.refresh_token.as_deref(),
        Some("next-good-anthropic")
    );
    assert!(refreshed.token_expires_at.unwrap() > 1);
    good.kill().await;

    let seen = seen.lock().unwrap().clone();
    assert!(seen.contains(&"revoked-openai".to_owned()), "{seen:?}");
    assert!(seen.contains(&"revoked-anthropic".to_owned()), "{seen:?}");
    assert_eq!(
        seen.iter()
            .filter(|refresh| *refresh == "good-anthropic")
            .count(),
        1,
        "{seen:?}"
    );
    write_artifact(
        "oauth_refresh.json",
        &json!({
            "refused": {"health": health, "patches": refusals},
            "refreshed": {"health": good_health, "stored": {
                "refresh_token": refreshed.refresh_token,
                "token_expires_at": refreshed.token_expires_at,
            }},
            "tokenRequests": seen,
        }),
    );
}

#[tokio::test]
async fn adding_two_more_subscriptions_persists_separate_sessions_and_preserves_the_default() {
    async fn exchange(body: Bytes) -> Json<Value> {
        let code = url::form_urlencoded::parse(&body)
            .find(|(key, _)| key == "code")
            .unwrap()
            .1
            .into_owned();
        Json(json!({
            "access_token": format!("fixture-{code}"),
            "refresh_token": format!("renew-{code}"),
            "expires_in": 3600
        }))
    }
    let mut tokens = OwnedServer::start(Router::new().route("/openai/token", post(exchange))).await;
    let mut main =
        OwnedServer::start(crate::support::responses_mock::routes(post(main_reply))).await;
    let home = tempfile::tempdir().unwrap();
    let server = start(home.path(), vec![], &tokens.base, &main.base).await;
    let original = stored(home.path(), "main-openai");
    let mut accounts = Vec::new();
    for name in ["Work", "Research"] {
        let started = server
            .api
            .post(
                "/api/providers/subscriptions/openai/accounts/start",
                json!({"name":name}),
            )
            .await;
        let id = started["profile_id"].as_str().unwrap();
        assert_ne!(id, "main-openai");
        let url = url::Url::parse(started["auth_url"].as_str().unwrap()).unwrap();
        let state = url.query_pairs().find(|(key, _)| key == "state").unwrap().1;
        let result = server.api.post(&format!("/api/providers/{id}/connect-oauth/complete"), json!({
            "session_id": started["session_id"], "redirect_url": format!("http://localhost:1455/auth/callback?code={name}&state={state}")
        })).await;
        assert_eq!(result["status"], "connected");
        accounts.push((id.to_owned(), name));
    }
    let config = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    assert_eq!(config.chat_model_choice.unwrap().profile_id, "main-openai");
    assert!(stored(home.path(), "main-openai") == original);
    for (id, name) in accounts {
        assert!(config.profiles.iter().any(|p| p.id == id && p.name == name));
        assert!(stored(home.path(), &id).access_token == Some(format!("fixture-{name}")));
    }
    server.kill().await;
    main.stop().await;
    tokens.stop().await;
}
