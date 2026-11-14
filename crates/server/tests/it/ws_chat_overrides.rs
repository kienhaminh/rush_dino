use crate::support;

use std::{path::Path, time::Duration};

use axum::Router;
use futures::{SinkExt, StreamExt};
use reqwest::StatusCode;
use rushdino_common::config::{AuthMethod, Provider, ProviderProfile};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio_tungstenite::{connect_async, tungstenite::Message};

async fn create_test_app(home: &Path) -> Router {
    let default_profile = ProviderProfile {
        id: "offline-default".to_owned(),
        name: "Offline Default".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        base_url: Some("http://127.0.0.1:9/v1".to_owned()),
    };
    let override_profile = ProviderProfile {
        id: "offline-override".to_owned(),
        name: "Offline Override".to_owned(),
        provider_kind: Provider::Anthropic,
        auth_method: AuthMethod::ApiKey,
        base_url: Some("http://127.0.0.1:9".to_owned()),
    };
    rushdino_common::init::ensure_rushdino_dir_at(home).unwrap();
    let mut config = rushdino_common::AppConfig::load_from_path(&home.join("config.toml")).unwrap();
    config.chat_model_choice = Some(support::chat_on("offline-openai", "gpt-6.1-terra"));
    config.profiles = vec![
        default_profile,
        override_profile,
        ProviderProfile {
            id: "offline-openai".to_owned(),
            name: "Offline OpenAI".to_owned(),
            provider_kind: Provider::OpenAI,
            auth_method: AuthMethod::ApiKey,
            base_url: Some("http://127.0.0.1:9/v1".to_owned()),
        },
    ];
    let credentials = rushdino_common::CredentialsConfig {
        profiles: ["offline-default", "offline-override", "offline-openai"]
            .into_iter()
            .map(|id| {
                (
                    id.to_owned(),
                    rushdino_common::config::ProfileSecrets {
                        api_key: Some("fixture-key".to_owned()),
                        ..Default::default()
                    },
                )
            })
            .collect(),
        ..Default::default()
    };
    support::build_test_app(home, config, credentials).await
}

async fn spawn_test_server(home: &Path) -> (String, tokio::task::JoinHandle<()>) {
    let app = create_test_app(home).await;
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind test listener");
    let addr = listener.local_addr().expect("listener addr");
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.expect("serve test app");
    });
    (format!("http://{addr}"), server)
}

async fn wait_for_run(base_url: &str, conversation_id: &str) -> Value {
    let client = reqwest::Client::new();

    for _ in 0..40 {
        let response = client
            .get(format!("{base_url}/api/runs"))
            .query(&[("conversationId", conversation_id), ("limit", "1")])
            .send()
            .await
            .expect("query runs");
        assert_eq!(response.status(), StatusCode::OK);

        let body: Value = response.json().await.expect("parse runs response");
        if let Some(run) = body["items"].as_array().and_then(|items| items.first()) {
            return run.clone();
        }

        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    panic!("expected run for conversation {conversation_id}");
}

#[tokio::test]
async fn websocket_chat_persists_override_metadata_in_run_snapshot() {
    let home = tempfile::tempdir().expect("create temp home");
    let (base_url, server) = spawn_test_server(home.path()).await;
    let ws_url = base_url.replacen("http://", "ws://", 1) + "/api/ws/chat";
    // A selected, persisted user conversation owns its run and provider override.
    let requested_conversation_id = "desktop";

    let (mut socket, _response) = connect_async(&ws_url).await.expect("connect websocket");

    socket
        .send(Message::Text(
            json!({
                "conversation_id": requested_conversation_id,
                "message": "Use the override profile",
                "profile_id": "offline-override",
                "model": "override-model",
                "thinking_mode": "high",
            })
            .to_string(),
        ))
        .await
        .expect("send chat payload");

    let run = wait_for_run(&base_url, requested_conversation_id).await;
    assert_eq!(run["conversationId"], requested_conversation_id);
    assert_eq!(run["provider"], "anthropic");
    assert_eq!(run["model"], "override-model");
    assert_eq!(run["fallbackProfileId"], "offline-override");

    if let Some(Ok(message)) = socket.next().await {
        assert!(
            matches!(message, Message::Text(_) | Message::Close(_)),
            "unexpected websocket frame: {message:?}"
        );
    }

    let _ = socket.close(None).await;
    server.abort();
    let _ = server.await;
}

#[tokio::test]
async fn unknown_permission_policy_is_rejected_on_chat_surfaces() {
    let home = tempfile::tempdir().unwrap();
    let (base_url, server) = spawn_test_server(home.path()).await;
    let client = reqwest::Client::new();
    for (path, body) in [
        (
            "/api/chat",
            json!({"message": "hello", "permission_policy": "unknown"}),
        ),
        (
            "/api/runs",
            json!({"message": "hello", "permissionPolicy": "unknown"}),
        ),
    ] {
        let response = client
            .post(format!("{base_url}{path}"))
            .json(&body)
            .send()
            .await
            .unwrap();
        assert!(
            response.status().is_client_error(),
            "{path}: {}",
            response.status()
        );
    }
    let ws_url = base_url.replacen("http://", "ws://", 1) + "/api/ws/chat";
    let (mut socket, _) = connect_async(&ws_url).await.unwrap();
    socket
        .send(Message::Text(
            json!({"message": "hello", "permission_policy": "unknown"}).to_string(),
        ))
        .await
        .unwrap();
    let frame = tokio::time::timeout(Duration::from_secs(5), socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let payload: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
    assert_eq!(payload["type"], "error");
    assert!(payload["message"]
        .as_str()
        .unwrap()
        .contains("invalid chat request"));
    let runs: Value = client
        .get(format!("{base_url}/api/runs"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(runs["items"].as_array().unwrap().is_empty());
    server.abort();
}

/// The default server must reject excess connections even when E2E children use relaxed limits.
#[tokio::test]
async fn production_websocket_limiter_rejects_the_sixth_rapid_connection() {
    let home = tempfile::tempdir().expect("create temp home");
    let (base_url, server) = spawn_test_server(home.path()).await;
    let ws_url = base_url.replacen("http://", "ws://", 1) + "/api/ws/chat";
    let started = std::time::Instant::now();
    let mut sockets = Vec::new();
    for _ in 0..5 {
        let (socket, response) = connect_async(&ws_url)
            .await
            .expect("production burst allowed");
        assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);
        sockets.push(socket);
    }
    let rejected = connect_async(&ws_url)
        .await
        .expect_err("sixth connect rejected");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "burst must precede refill"
    );
    let tokio_tungstenite::tungstenite::Error::Http(response) = rejected else {
        panic!("expected HTTP rate limit, got {rejected:?}");
    };
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(response.headers()["retry-after"], "1");
    for mut socket in sockets {
        let _ = socket.close(None).await;
    }
    server.abort();
}

/// A stale deployment environment cannot relax production admission.
#[tokio::test]
async fn production_startup_rejects_sixth_connection_with_obsolete_test_env() {
    use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Error};

    let home = tempfile::tempdir().unwrap();
    let (port, secret) = configure_child_server(home.path());
    let obsolete_key = ["RUSHDINO_TEST", "RELAX_RATE_LIMITS"].join("_");
    let server = support::server::start_production_server_with_env(
        home.path(),
        port,
        secret,
        &[(obsolete_key.as_str(), "1")],
    )
    .await;
    let ws_url = format!("ws://127.0.0.1:{port}/api/ws/chat");
    let started = std::time::Instant::now();
    let mut sockets = Vec::new();
    for attempt in 0..6 {
        let mut request = ws_url.clone().into_client_request().unwrap();
        request.headers_mut().insert(
            "authorization",
            support::signed::authorization(secret, "GET", "/api/ws/chat", b"")
                .parse()
                .unwrap(),
        );
        let result = connect_async(request).await;
        if attempt < 5 {
            let (socket, response) = result.expect("production burst allowed");
            assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);
            sockets.push(socket);
        } else {
            assert!(
                started.elapsed() < Duration::from_secs(1),
                "burst must precede refill"
            );
            match result {
                Err(Error::Http(response)) => {
                    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
                    assert_eq!(response.headers()["retry-after"], "1");
                }
                Ok((_, response)) => panic!(
                    "sixth production connection returned {} instead of 429",
                    response.status()
                ),
                Err(error) => panic!("expected HTTP rate limit, got {error:?}"),
            }
        }
    }
    for mut socket in sockets {
        let _ = socket.close(None).await;
    }
    server.kill().await;
}

fn configure_child_server(home: &Path) -> (u16, &'static str) {
    rushdino_common::init::ensure_rushdino_dir_at(home).unwrap();
    let mut config = rushdino_common::AppConfig::load_from_path(&home.join("config.toml")).unwrap();
    let port = support::free_port();
    config.host = "127.0.0.1".into();
    config.port = port;
    config.web.enabled = false;
    config.save_to_path(&home.join("config.toml")).unwrap();
    let secret = "production-rate-regression-secret";
    rushdino_common::CredentialsConfig {
        api_secret: Some(secret.into()),
        ..Default::default()
    }
    .save_to_path(&home.join("credentials.toml"))
    .unwrap();
    (port, secret)
}

/// The child harness opts in explicitly and needs no environment admission switch.
#[tokio::test]
async fn explicit_test_server_allows_rapid_websocket_connections() {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;

    let home = tempfile::tempdir().unwrap();
    let (port, secret) = configure_child_server(home.path());
    let server = support::server::start_server(home.path(), port, secret).await;
    let ws_url = format!("ws://127.0.0.1:{port}/api/ws/chat");
    let started = std::time::Instant::now();
    let mut sockets = Vec::new();
    for _ in 0..10 {
        let mut request = ws_url.clone().into_client_request().unwrap();
        request.headers_mut().insert(
            "authorization",
            support::signed::authorization(secret, "GET", "/api/ws/chat", b"")
                .parse()
                .unwrap(),
        );
        let (socket, response) = connect_async(request)
            .await
            .expect("explicit test burst allowed");
        assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);
        sockets.push(socket);
    }
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "burst must precede production refill"
    );
    for mut socket in sockets {
        let _ = socket.close(None).await;
    }
    server.kill().await;
}
