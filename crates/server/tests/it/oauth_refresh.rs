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
    config.knowledge_graph.enabled = false;
    config.profiles.push(ProviderProfile {
        id: "main-openai".into(),
        name: "Main OpenAI".into(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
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
            api_key: Some("main-openai-test-key".into()),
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
        ("openai-oauth", "gpt-5.3-codex"),
        ("anthropic-oauth", "claude-sonnet-5"),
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
            expired("good-anthropic"),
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
            .token_expires_at
            .is_some_and(|expiry| expiry > 1)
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
