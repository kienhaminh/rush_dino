use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post as route_post,
    Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rushdino_common::{
    config::{AuthMethod, Provider, ProviderProfile},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use url::Url;

use crate::support::{self, signed::OwnedServer};

#[derive(Clone)]
struct ExchangeFixture {
    status: StatusCode,
    body: Value,
    requests: Arc<Mutex<Vec<CapturedExchange>>>,
    gate: Option<ExchangeGate>,
}

#[derive(Clone, Default)]
struct ExchangeGate {
    started: Arc<Notify>,
    release: Arc<Notify>,
}

#[derive(Clone)]
struct CapturedExchange {
    authorization: Option<String>,
    body: Value,
}

async fn exchange(
    State(fixture): State<ExchangeFixture>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    fixture.requests.lock().unwrap().push(CapturedExchange {
        authorization: headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned),
        body,
    });
    if let Some(gate) = &fixture.gate {
        gate.started.notify_one();
        gate.release.notified().await;
    }
    (fixture.status, Json(fixture.body)).into_response()
}

struct World {
    base_url: String,
    state: rushdino_server::AppState,
    exchange: ExchangeFixture,
    _api_server: OwnedServer,
    _exchange_server: OwnedServer,
}

async fn world(
    home: &Path,
    config: AppConfig,
    exchange_status: StatusCode,
    exchange_body: Value,
) -> World {
    world_with_gate(home, config, exchange_status, exchange_body, None).await
}

async fn world_with_gate(
    home: &Path,
    config: AppConfig,
    exchange_status: StatusCode,
    exchange_body: Value,
    gate: Option<ExchangeGate>,
) -> World {
    let exchange_fixture = ExchangeFixture {
        status: exchange_status,
        body: exchange_body,
        requests: Arc::new(Mutex::new(Vec::new())),
        gate,
    };
    let exchange_server = OwnedServer::start(
        Router::new()
            .route("/api/v1/auth/keys", route_post(exchange))
            .with_state(exchange_fixture.clone()),
    )
    .await;
    let endpoint = format!("{}/api/v1/auth/keys", exchange_server.base);
    let (app, state) = support::build_test_app_with_openrouter_oauth_endpoint(
        home,
        config,
        CredentialsConfig::default(),
        &endpoint,
    )
    .await;
    let api_server = OwnedServer::start(app).await;
    World {
        base_url: api_server.base.clone(),
        state,
        exchange: exchange_fixture,
        _api_server: api_server,
        _exchange_server: exchange_server,
    }
}

async fn post(
    client: &reqwest::Client,
    base_url: &str,
    path: &str,
    body: Value,
) -> (StatusCode, Value) {
    let response = client
        .post(format!("{base_url}{path}"))
        .json(&body)
        .send()
        .await
        .expect("send API request");
    let status = response.status();
    let body = response.json().await.expect("API response is JSON");
    (status, body)
}

async fn start(
    client: &reqwest::Client,
    world: &World,
    callback_url: &str,
    state: &str,
) -> (StatusCode, Value) {
    post(
        client,
        &world.base_url,
        "/api/providers/openrouter/connect/start",
        json!({ "callback_url": callback_url, "state": state }),
    )
    .await
}

fn redirect_url(callback_url: &str, code: &str, state: &str) -> String {
    let mut url = Url::parse(callback_url).unwrap();
    url.query_pairs_mut()
        .append_pair("code", code)
        .append_pair("state", state);
    url.to_string()
}

fn s256(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

fn receipt() {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("openrouter-oauth.json");
    std::fs::create_dir_all(path.parent().unwrap()).expect("create receipt directory");
    std::fs::write(
        &path,
        serde_json::to_vec_pretty(&json!({
            "scenario": "openrouter-oauth-connect",
            "result": "passed",
            "exchange_request_count": 1,
            "api_key_returned_to_client": false,
            "api_key_written_to_config": false,
            "profile_written_after_success": true
        }))
        .unwrap(),
    )
    .expect("write repeatable receipt");
}

#[tokio::test]
async fn openrouter_oauth_exchange_persists_key_and_returns_only_profile_identity() {
    let home = tempfile::tempdir().unwrap();
    let world = world(
        home.path(),
        AppConfig::default(),
        StatusCode::OK,
        json!({ "key": "sk-or-v1-openrouter-test-secret" }),
    )
    .await;
    let client = reqwest::Client::new();
    let callback_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let callback_url = format!(
        "http://localhost:{}/openrouter/callback",
        callback_listener.local_addr().unwrap().port()
    );
    let native_state = "native-random-state-4a1";

    let (status, started) = start(&client, &world, &callback_url, native_state).await;
    assert_eq!(status, StatusCode::OK);
    let profile_id = started["profile_id"].as_str().unwrap();
    let session_id = started["session_id"].as_str().unwrap();
    let auth_url = Url::parse(started["auth_url"].as_str().unwrap()).unwrap();
    assert_eq!(
        auth_url.origin().ascii_serialization(),
        "https://openrouter.ai"
    );
    let query: std::collections::HashMap<_, _> = auth_url.query_pairs().into_owned().collect();
    assert_eq!(query["callback_url"], callback_url);
    assert_eq!(query["state"], native_state);
    assert_eq!(query["key_label"], "RushDino");
    assert_eq!(query["code_challenge_method"], "S256");
    assert_eq!(
        world
            .state
            .pending_openrouter_oauth
            .get(session_id)
            .await
            .is_some(),
        true
    );
    let before = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    assert!(
        before.profiles.is_empty(),
        "start must not persist a profile"
    );

    let redirect = redirect_url(&callback_url, "fixture-code", native_state);
    let (status, completed) = post(
        &client,
        &world.base_url,
        "/api/providers/openrouter/connect/complete",
        json!({ "session_id": session_id, "redirect_url": redirect }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{completed}");
    assert_eq!(
        completed,
        json!({ "status": "connected", "profile_id": profile_id })
    );
    assert!(!completed
        .to_string()
        .contains("sk-or-v1-openrouter-test-secret"));
    assert!(world
        .state
        .pending_openrouter_oauth
        .get(session_id)
        .await
        .is_none());

    let requests = world.exchange.requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert!(request.authorization.is_none());
    assert_eq!(request.body["code"], "fixture-code");
    assert_eq!(request.body["code_challenge_method"], "S256");
    let verifier = request.body["code_verifier"].as_str().unwrap();
    assert_eq!(query["code_challenge"], s256(verifier));
    drop(requests);

    let config = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    let profile = config
        .profiles
        .iter()
        .find(|profile| profile.id == profile_id)
        .unwrap();
    assert_eq!(profile.name, "OpenRouter");
    assert_eq!(profile.provider_kind, Provider::OpenRouter);
    assert_eq!(profile.auth_method, AuthMethod::ApiKey);
    assert_eq!(profile.default_model, "openrouter/auto");
    assert_eq!(profile.base_url, None);
    let credentials =
        CredentialsConfig::load_from_path(&home.path().join("credentials.toml")).unwrap();
    assert_eq!(
        credentials.profiles[profile_id].api_key.as_deref(),
        Some("sk-or-v1-openrouter-test-secret")
    );
    let config_text = std::fs::read_to_string(home.path().join("config.toml")).unwrap();
    assert!(!config_text.contains("sk-or-v1-openrouter-test-secret"));

    let (status, replay) = post(
        &client,
        &world.base_url,
        "/api/providers/openrouter/connect/complete",
        json!({ "session_id": session_id, "redirect_url": redirect_url(&callback_url, "fixture-code", native_state) }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{replay}");
    assert_eq!(world.exchange.requests.lock().unwrap().len(), 1);
    receipt();
}

#[tokio::test]
async fn openrouter_oauth_rejects_invalid_callback_state_expired_session_and_cancel_isolated() {
    let home = tempfile::tempdir().unwrap();
    let openai = ProviderProfile {
        id: "openai-oauth".into(),
        name: "OpenAI OAuth".into(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::OAuth,
        default_model: "gpt-5.3-codex".into(),
        base_url: None,
    };
    let world = world(
        home.path(),
        AppConfig {
            profiles: vec![openai],
            ..AppConfig::default()
        },
        StatusCode::OK,
        json!({ "key": "unused" }),
    )
    .await;
    let client = reqwest::Client::new();
    let callback_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let callback_url = format!(
        "http://localhost:{}/openrouter/callback",
        callback_listener.local_addr().unwrap().port()
    );

    for invalid in [
        "http://localhost:0/openrouter/callback".to_owned(),
        "https://localhost:1455/openrouter/callback".to_owned(),
        "http://127.0.0.1:1455/openrouter/callback".to_owned(),
        "http://user@localhost:1455/openrouter/callback".to_owned(),
        "http://localhost:1455/openrouter/callback?other=value".to_owned(),
        "http://localhost:1455/openrouter/callback#fragment".to_owned(),
        "http://localhost:1455/other".to_owned(),
    ] {
        let (status, _) = start(&client, &world, &invalid, "valid-state").await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "accepted callback {invalid}"
        );
    }
    for invalid_state in ["", "   ", &"s".repeat(257)] {
        let (status, _) = start(&client, &world, &callback_url, invalid_state).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "accepted invalid state");
    }

    let port = callback_listener.local_addr().unwrap().port();
    for index in 0..6 {
        let state = format!("expected-{index}");
        let redirect = match index {
            0 => redirect_url(
                &format!("http://127.0.0.1:{port}/openrouter/callback"),
                "code",
                &state,
            ),
            1 => redirect_url(&callback_url, "code", "wrong-state"),
            2 => format!("{callback_url}?code=a&code=b&state={state}"),
            3 => format!("{callback_url}?code=a&state={state}&state={state}"),
            4 => format!("{callback_url}?code=a"),
            _ => format!("{callback_url}?code=a&state={state}#fragment"),
        };
        let (start_status, started) = start(&client, &world, &callback_url, &state).await;
        assert_eq!(start_status, StatusCode::OK);
        let (status, body) = post(
            &client,
            &world.base_url,
            "/api/providers/openrouter/connect/complete",
            json!({ "session_id": started["session_id"], "redirect_url": redirect }),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "accepted redirect {redirect}: {body}"
        );
    }
    assert!(world.exchange.requests.lock().unwrap().is_empty());
    let config = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    assert!(config
        .profiles
        .iter()
        .all(|profile| profile.provider_kind != Provider::OpenRouter));

    let (status, started) = start(&client, &world, &callback_url, "expired-state").await;
    assert_eq!(status, StatusCode::OK);
    let expired_id = started["session_id"].as_str().unwrap();
    let mut pending = world
        .state
        .pending_openrouter_oauth
        .get(expired_id)
        .await
        .unwrap();
    pending.created_at = Instant::now() - Duration::from_secs(301);
    world
        .state
        .pending_openrouter_oauth
        .insert(expired_id.to_owned(), pending)
        .await;
    let (status, _) = post(
        &client,
        &world.base_url,
        "/api/providers/openrouter/connect/complete",
        json!({ "session_id": expired_id, "redirect_url": redirect_url(&callback_url, "code", "expired-state") }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, started) = start(&client, &world, &callback_url, "cancel-state").await;
    assert_eq!(status, StatusCode::OK);
    let cancel_id = started["session_id"].as_str().unwrap();
    let (status, openai) = post(
        &client,
        &world.base_url,
        "/api/providers/openai-oauth/connect-oauth/start",
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{openai}");
    let openai_session_id = openai["session_id"].as_str().unwrap();
    let (status, cancelled) = post(
        &client,
        &world.base_url,
        "/api/providers/openrouter/connect/cancel",
        json!({ "session_id": cancel_id }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cancelled, json!({ "status": "cancelled" }));
    assert!(world
        .state
        .pending_openrouter_oauth
        .get(cancel_id)
        .await
        .is_none());
    assert!(world
        .state
        .pending_oauth
        .get(openai_session_id)
        .await
        .is_some());
    let (status, cancelled_again) = post(
        &client,
        &world.base_url,
        "/api/providers/openrouter/connect/cancel",
        json!({ "session_id": cancel_id }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cancelled_again, json!({ "status": "cancelled" }));
    assert!(world.exchange.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn openrouter_oauth_exchange_errors_missing_key_and_concurrent_replay_do_not_leak_or_orphan()
{
    let client = reqwest::Client::new();
    for (exchange_status, exchange_body, expected_status) in [
        (
            StatusCode::BAD_REQUEST,
            json!({ "error": "exchange failed with sk-or-v1-upstream-secret" }),
            StatusCode::BAD_GATEWAY,
        ),
        (StatusCode::OK, json!({}), StatusCode::BAD_GATEWAY),
        (
            StatusCode::OK,
            json!({ "key": "  " }),
            StatusCode::BAD_GATEWAY,
        ),
    ] {
        let home = tempfile::tempdir().unwrap();
        let world = world(
            home.path(),
            AppConfig::default(),
            exchange_status,
            exchange_body,
        )
        .await;
        let callback_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let callback_url = format!(
            "http://localhost:{}/openrouter/callback",
            callback_listener.local_addr().unwrap().port()
        );
        let (status, started) = start(&client, &world, &callback_url, "error-state").await;
        assert_eq!(status, StatusCode::OK);
        let (status, body) = post(
            &client,
            &world.base_url,
            "/api/providers/openrouter/connect/complete",
            json!({ "session_id": started["session_id"], "redirect_url": redirect_url(&callback_url, "code", "error-state") }),
        )
        .await;
        assert_eq!(status, expected_status, "{body}");
        assert!(!body.to_string().contains("sk-or-v1-upstream-secret"));
        assert!(AppConfig::load_from_path(&home.path().join("config.toml"))
            .unwrap()
            .profiles
            .is_empty());
        let credentials =
            CredentialsConfig::load_from_path(&home.path().join("credentials.toml")).unwrap();
        assert!(credentials.profiles.is_empty());
    }

    let home = tempfile::tempdir().unwrap();
    let world = world(
        home.path(),
        AppConfig::default(),
        StatusCode::OK,
        json!({ "key": "sk-or-v1-race-secret" }),
    )
    .await;
    let callback_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let callback_url = format!(
        "http://localhost:{}/openrouter/callback",
        callback_listener.local_addr().unwrap().port()
    );
    let (status, started) = start(&client, &world, &callback_url, "race-state").await;
    assert_eq!(status, StatusCode::OK);
    let session_id = started["session_id"].as_str().unwrap();
    let body = json!({
        "session_id": session_id,
        "redirect_url": redirect_url(&callback_url, "code", "race-state")
    });
    let (left, right) = tokio::join!(
        post(
            &client,
            &world.base_url,
            "/api/providers/openrouter/connect/complete",
            body.clone()
        ),
        post(
            &client,
            &world.base_url,
            "/api/providers/openrouter/connect/complete",
            body
        ),
    );
    let statuses = [left.0, right.0];
    assert_eq!(
        statuses
            .iter()
            .filter(|status| **status == StatusCode::OK)
            .count(),
        1
    );
    assert_eq!(
        statuses
            .iter()
            .filter(|status| **status == StatusCode::BAD_REQUEST)
            .count(),
        1
    );
    assert_eq!(world.exchange.requests.lock().unwrap().len(), 1);
    let config = AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    assert_eq!(config.profiles.len(), 1);
    assert_eq!(config.profiles[0].provider_kind, Provider::OpenRouter);
}

#[tokio::test]
async fn openrouter_oauth_cancel_during_exchange_prevents_local_persistence() {
    let home = tempfile::tempdir().unwrap();
    let gate = ExchangeGate::default();
    let world = world_with_gate(
        home.path(),
        AppConfig::default(),
        StatusCode::OK,
        json!({ "key": "sk-or-v1-cancelled-secret" }),
        Some(gate.clone()),
    )
    .await;
    let client = reqwest::Client::new();
    let callback_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let callback_url = format!(
        "http://localhost:{}/openrouter/callback",
        callback_listener.local_addr().unwrap().port()
    );
    let (status, started) = start(&client, &world, &callback_url, "cancel-in-flight").await;
    assert_eq!(status, StatusCode::OK);
    let session_id = started["session_id"].as_str().unwrap().to_owned();
    let api_url = world.base_url.clone();
    let completion_client = client.clone();
    let redirect = redirect_url(&callback_url, "code", "cancel-in-flight");
    let completion = tokio::spawn(async move {
        post(
            &completion_client,
            &api_url,
            "/api/providers/openrouter/connect/complete",
            json!({ "session_id": session_id, "redirect_url": redirect }),
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(5), gate.started.notified())
        .await
        .expect("exchange should reach the mock");

    let (status, cancelled) = tokio::time::timeout(
        Duration::from_secs(5),
        post(
            &client,
            &world.base_url,
            "/api/providers/openrouter/connect/cancel",
            json!({ "session_id": started["session_id"] }),
        ),
    )
    .await
    .expect("cancel should return while exchange is waiting");
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cancelled, json!({ "status": "cancelled" }));
    gate.release.notify_one();
    let (completion_status, completion_body) =
        tokio::time::timeout(Duration::from_secs(5), completion)
            .await
            .expect("completion should finish after exchange resumes")
            .unwrap();
    assert_eq!(
        completion_status,
        StatusCode::BAD_REQUEST,
        "{completion_body}"
    );
    assert!(AppConfig::load_from_path(&home.path().join("config.toml"))
        .unwrap()
        .profiles
        .is_empty());
    assert!(
        CredentialsConfig::load_from_path(&home.path().join("credentials.toml"))
            .unwrap()
            .profiles
            .is_empty()
    );
    assert!(!completion_body
        .to_string()
        .contains("sk-or-v1-cancelled-secret"));
}

#[tokio::test]
async fn openrouter_oauth_expiry_during_exchange_prevents_local_persistence() {
    let home = tempfile::tempdir().unwrap();
    let gate = ExchangeGate::default();
    let world = world_with_gate(
        home.path(),
        AppConfig::default(),
        StatusCode::OK,
        json!({ "key": "sk-or-v1-expired-secret" }),
        Some(gate.clone()),
    )
    .await;
    let client = reqwest::Client::new();
    let callback_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let callback_url = format!(
        "http://localhost:{}/openrouter/callback",
        callback_listener.local_addr().unwrap().port()
    );
    let (status, started) = start(&client, &world, &callback_url, "expire-in-flight").await;
    assert_eq!(status, StatusCode::OK);
    let session_id = started["session_id"].as_str().unwrap().to_owned();

    let api_url = world.base_url.clone();
    let completion_client = client.clone();
    let redirect = redirect_url(&callback_url, "code", "expire-in-flight");
    let completion_session_id = session_id.clone();
    let completion = tokio::spawn(async move {
        post(
            &completion_client,
            &api_url,
            "/api/providers/openrouter/connect/complete",
            json!({ "session_id": completion_session_id, "redirect_url": redirect }),
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(5), gate.started.notified())
        .await
        .expect("exchange should reach the mock");
    let mut pending = world
        .state
        .pending_openrouter_oauth
        .get(&session_id)
        .await
        .unwrap();
    pending.created_at = Instant::now() - Duration::from_secs(301);
    world
        .state
        .pending_openrouter_oauth
        .insert(session_id, pending)
        .await;
    gate.release.notify_one();
    let (status, body) = tokio::time::timeout(Duration::from_secs(5), completion)
        .await
        .expect("completion should finish after exchange resumes")
        .unwrap();
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(AppConfig::load_from_path(&home.path().join("config.toml"))
        .unwrap()
        .profiles
        .is_empty());
    assert!(
        CredentialsConfig::load_from_path(&home.path().join("credentials.toml"))
            .unwrap()
            .profiles
            .is_empty()
    );
}
